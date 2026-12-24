// A friend in an outfit that goes with another model is dressed here without the game standing still: included into
// `hook.rs`. Written for Leonida.
//
// The engine asks the title for that model and its look in the background (`ensure_coop_remote_donor_streamed`), and waits
// for them before it puts the friend's outfit together. Right after it had asked it called what its table names a hold of an
// outfit, `0x1db7ca0`. It is none. It has the title go through all its outfits three times, as the title does at each update
// by itself (`0x279fbd0`), and if this one is not there it loads everything that was asked for, at once (`0x59634c0`): what
// had been asked for a moment ago, on the main thread, as a friend came in. Nothing is written down for it, so nothing was
// held. With the look loaded it was called a second time, for nothing, or for the same.
//
// None of the three is left. The friend is there meanwhile, in what the title gives their model. They are waited for by the
// clock, and no longer by ninety updates, which are less than a second on a fast PC and were enough only because nothing was
// waited for. After that the outfit is put together all the same, and is waited for as anybody's is (`leonida_outfit.rs`).

/// So long the model that an outfit goes with is waited for.
const DONOR_AWAITED_MS: u64 = 5_000;

#[cfg(test)]
mod leonida_donor_tests {
    use super::fake_title::{self, BASE, Kind, Title};
    use super::leonida_clothes_tests::{LOADED, MODEL, over, street, worn};
    use super::*;
    use crate::coop::{BagKind, OutfitSlotItem};

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];
    const DONOR: u64 = 0xD0_0D;
    const FRIEND: u32 = 7;

    /// Whether the other model's look is there; how often it was asked for and let go of; and how often the game stood still.
    static IS_THERE: AtomicBool = AtomicBool::new(false);
    static ASKED_FOR: AtomicU32 = AtomicU32::new(0);
    static LET_GO_OF: AtomicU32 = AtomicU32::new(0);
    static STOOD_STILL: AtomicU32 = AtomicU32::new(0);

    extern "system" fn number_of(model: u64, to: *mut u32, _: u32) {
        // SAFETY: where the title is told to put it.
        unsafe { *to = model as u32 };
    }
    extern "system" fn look_of(to: *mut Appearance12, model: u32, _: u32) -> *mut Appearance12 {
        // SAFETY: as above.
        unsafe { *to = Appearance12 { look_id: model + 1, filed_hash: model + 1, lod_mask: 1, ..Appearance12::default() } };
        to
    }
    #[allow(clippy::too_many_arguments)]
    extern "system" fn asks(
        what: *mut u32, _: *const u32, _: *const u8, _: *const u32, _: u8, _: u8, uses_look: u8, vector: *mut AlignedZero32,
    ) {
        assert_eq!(vector as usize % 16, 0);
        // SAFETY: as above.
        unsafe { *what = 5 };
        ASKED_FOR.fetch_add(u32::from(uses_look), Ordering::SeqCst);
    }
    extern "system" fn is_there(_: *const StreamReq24) -> u8 {
        u8::from(IS_THERE.load(Ordering::SeqCst))
    }
    extern "system" fn lets_go(_: *mut StreamReq24) {
        LET_GO_OF.fetch_add(1, Ordering::SeqCst);
    }
    /// As the title has it: what is not there is loaded before it comes back.
    extern "system" fn loads_all_now(_: *const [u8; 12]) {
        STOOD_STILL.fetch_add(1, Ordering::SeqCst);
        IS_THERE.store(true, Ordering::SeqCst);
    }

    fn forget() {
        COOP_REMOTE_DONOR_PINS.lock().unwrap().clear();
        COOP_APPLIED_PED_BAGS.lock().unwrap().clear();
        COOP_LAST_PED_BAGS.lock().unwrap().clear();
        COMPOSED_OUTFIT_QUEUE.lock().unwrap().clear();
        COMPOSED_STRIP_STATES.lock().unwrap().clear();
        clear_coop_ped_appearance_retry(FRIEND);
        [&ASKED_FOR, &LET_GO_OF, &STOOD_STILL].into_iter().for_each(|n| n.store(0, Ordering::SeqCst));
        IS_THERE.store(false, Ordering::SeqCst);
    }

    fn lobby() -> Title {
        let mut t = street();
        let of = |f: *const ()| f as u64 - BASE;
        t.table.fn_get_model_id_from_hash64 = of(number_of as *const ());
        t.table.fn_get_model_look_appearance = of(look_of as *const ());
        t.table.fn_request_model_and_look_async = of(asks as *const ());
        t.table.fn_is_stream_req_loaded = of(is_there as *const ());
        t.table.fn_stream_req_dtor = of(lets_go as *const ());
        t.table.fn_pin_outfit_record = of(loads_all_now as *const ());
        forget();
        t
    }

    /// A friend here, and the word of what they wear.
    fn comes(t: &Title) -> (u64, BagKind) {
        let friend = t.make(Kind::Ped, HERE);
        fake_title::set_model(friend, MODEL);
        let bag = BagKind::PedAppearance {
            ped_model_hash: MODEL,
            outfit_hash: 0,
            walk_arch_hash: 0,
            items: (1..=4).map(|i| OutfitSlotItem { item_hash: 0x700 | i, slot_hash: 0x44 }).collect(),
            body: crate::coop::PedBodyParams::default(),
            donor_model_hash: DONOR,
            donor_outfit_handle: 0,
            hair_color_primary: 0,
            appearance_flags: 0,
        };
        (friend, bag)
    }

    /// Updates of the engine's, as it goes on with a friend's clothes: whether they were seen at each.
    fn updates(t: &Title, friend: u64, many: usize) -> bool {
        (0..many).all(|_| {
            if coop_ped_appearance_retry_due(FRIEND, friend) {
                replay_cached_remote_ped_appearance_bag(BASE, &t.table, FRIEND, friend);
            }
            step_outfits(BASE, &t.table);
            fake_title::is_there_for_all(friend)[1]
        })
    }

    fn pieces_on(t: &Title, friend: u64) -> Option<usize> {
        worn(t, friend).map(|worn| worn.pieces.len())
    }

    /// The other model and its look take their time, and so does the outfit: the game goes on, the friend is seen all along,
    /// and has it on in the end, whole. The look is asked for once.
    #[test]
    fn a_friend_in_another_models_outfit_is_dressed_while_the_game_goes_on() {
        let t = lobby();
        LOADED.store(false, Ordering::SeqCst);
        let (friend, bag) = comes(&t);
        enqueue_remote_ped_appearance_bag(BASE, &t.table, FRIEND, friend, &bag);
        assert_eq!(STOOD_STILL.load(Ordering::SeqCst), 0, "what was asked for in the background is not loaded at once");
        assert!(updates(&t, friend, 400), "longer than ninety updates, and seen");
        assert!(COMPOSED_OUTFIT_QUEUE.lock().unwrap().is_empty() && pieces_on(&t, friend).is_none(), "not before the look is there");
        IS_THERE.store(true, Ordering::SeqCst);
        assert!(updates(&t, friend, 60) && pieces_on(&t, friend).is_none());
        assert!(!coop_ped_appearance_retry_due(FRIEND, friend) && !COMPOSED_OUTFIT_QUEUE.lock().unwrap().is_empty());
        LOADED.store(true, Ordering::SeqCst);
        assert!(updates(&t, friend, 2));
        assert_eq!((pieces_on(&t, friend), ASKED_FOR.load(Ordering::SeqCst)), (Some(4), 1));
        assert_eq!(STOOD_STILL.load(Ordering::SeqCst), 0);
        release_coop_streaming_pins_for_transition(BASE, &t.table);
        assert_eq!(LET_GO_OF.load(Ordering::SeqCst), 1, "it was held by that question, and is let go of with it");
        forget();
        over();
    }

    /// A look that is there already is not waited for; one that never comes is for a while, and then the friend has on what
    /// this game has of their outfit.
    #[test]
    fn a_look_that_never_comes_does_not_leave_a_friend_undressed() {
        let t = lobby();
        IS_THERE.store(true, Ordering::SeqCst);
        let (friend, bag) = comes(&t);
        enqueue_remote_ped_appearance_bag(BASE, &t.table, FRIEND, friend, &bag);
        assert!(updates(&t, friend, 2));
        assert_eq!((pieces_on(&t, friend), STOOD_STILL.load(Ordering::SeqCst)), (Some(4), 0));
        forget();
        let (friend, bag) = comes(&t);
        enqueue_remote_ped_appearance_bag(BASE, &t.table, FRIEND, friend, &bag);
        assert!(updates(&t, friend, 200) && pieces_on(&t, friend).is_none());
        COOP_REMOTE_DONOR_PINS.lock().unwrap().iter_mut().for_each(|pin| pin.until_ms = 0);
        assert!(updates(&t, friend, 3));
        assert_eq!((pieces_on(&t, friend), STOOD_STILL.load(Ordering::SeqCst)), (Some(4), 0));
        forget();
        over();
    }
}
