// The other players' clothes, put on their characters here: included into `hook.rs`. `step_outfits` is Menyoo DX12's
// `step_composed_outfit_queue` (MIT, docs/credits.md), adapted. Its main tick did this step, and it was left out with that
// tick: every outfit heard was put together, asked of the title and left in a queue that nobody looked at, and the others
// stood here in what the title gives anybody of their model.
//
// Only the character that stands for another player is dressed, in what they wear: nothing is given or unlocked, and this
// player's own is never touched. A piece this game does not have is left out, and counted in the log.

/// Whether they are dressed at all: `LEONIDA_ONLINE_OUTFITS=0` leaves them as the title makes them.
fn others_are_dressed() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let said = std::env::var("LEONIDA_ONLINE_OUTFITS").unwrap_or_default();
        !matches!(said.trim().to_ascii_lowercase().as_str(), "0" | "off")
    })
}

/// The detail an outfit that does not come is waited for with instead, by the updates it is still waited for: its pieces may
/// have none for far away. It is not asked for again: the title writes each question down in one of four lists, by its finest
/// detail (`0xb46b41`), and with the recipe takes back the one of all details alone (`0xc3c776`). An outfit asked for in seven,
/// in three and in one was wanted for ever, and with it one of the title's 192 places was gone. Nor was there anything to
/// gain: the title says of what it was asked first whether so much of it is there (`0x55b1fc0`).
fn less_detail(left: u8, now: u8) -> Option<u8> {
    match left {
        72 if now > 0x07 => Some(0x07),
        56 if now > 0x03 => Some(0x03),
        40 if now > 0x01 => Some(0x01),
        _ => None,
    }
}

/// Has the title load an outfit: `(what is made of it, the outfit, 1, a vector, and thirty-two bytes twice)`, all of these
/// nothing. The title reads the vector by an instruction that ends the game if it is not on sixteen bytes (`0x7a0e80`, at
/// `0xb46b78`). It was sixteen bytes that lay wherever the program had put them: right in one build and not in the next. The
/// others it copies as they come, and whoever has the copy may ask as much of it: they lie the same way.
type LoadOutfit =
    extern "system" fn(*mut AlignedZero32, *const [u8; 12], u8, *const AlignedZero32, *const AlignedZero32, *const AlignedZero32);

fn load_outfit(base: u64, rvas: &RvaTable, outfit: &[u8; 12]) {
    // SAFETY: the title's own function by the table of its build, and all it reads is as it wants it, by its type.
    let load = unsafe { std::mem::transmute::<usize, LoadOutfit>((base + rvas.fn_request_metaped_handle_stream) as usize) };
    let nothing = AlignedZero32::default();
    load(&mut AlignedZero32::default(), outfit, 1, &nothing, &nothing, &nothing);
}

/// Puts on what the title has loaded, one outfit an update.
fn step_outfits(base: u64, rvas: &RvaTable) {
    // (While the title loads, an outfit is not waited for: it would be given up.)
    if !HAS_METAPED_WORK.load(Ordering::Acquire)
        || !has_metaped_composer_rvas(rvas)
        || COOP_TRANSITION_SETTLE_TICKS.load(Ordering::Relaxed) == 45
    {
        return;
    }
    let mut waiting = match COMPOSED_OUTFIT_QUEUE.try_lock() {
        Ok(mut queue) => std::mem::take(&mut *queue),
        Err(_) => return,
    };
    now_in("online: another player's clothes");
    let apply = if rvas.fn_apply_metaped_item_direct != 0 { rvas.fn_apply_metaped_item_direct } else { rvas.fn_apply_metaped_outfit_direct };
    // SAFETY: the title's own functions by the table of its build, as the engine this comes from calls them: an outfit is
    // twelve bytes; the last two of `put_on` are a vector each, on sixteen bytes.
    let (is_loaded, put_on, let_go) = unsafe {
        (
            std::mem::transmute::<usize, extern "system" fn(*const [u8; 12]) -> u8>((base + rvas.fn_is_metaped_handle_loaded) as usize),
            std::mem::transmute::<
                usize,
                extern "system" fn(u64, *const [u8; 12], u8, *const u8, *const AlignedZero32, *const AlignedZero32) -> u8,
            >((base + apply) as usize),
            std::mem::transmute::<usize, extern "system" fn(u32)>((base + rvas.fn_metaped_composer_release) as usize),
        )
    };
    let me = read_local_ped(base, rvas).unwrap_or(0);
    let worn = |ped, state, bare| {
        if let Ok(mut states) = COMPOSED_STRIP_STATES.try_lock() {
            states.push((ped, state, bare));
        }
    };
    let mut still = VecDeque::new();
    let mut dressed = false;
    while let Some(mut one) = waiting.pop_front() {
        let there = one.ped != me && trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, one.ped);
        // (One the title is still making waits, and nobody is dressed who is being taken away: `leonida_all_there.rs`.)
        let whole = there && person_is_all_there(base, rvas, one.ped, entity_number(rvas, one.ped));
        if !there || whole && !ped_has_metaped(base, rvas, one.ped) {
            let_go(one.state);
            one.prev_state_to_release.into_iter().for_each(|before| let_go(before));
            continue;
        }
        if whole && !dressed && is_loaded(&one.handle12b) != 0 {
            // (Nothing is held here: what the table calls a hold, `0x1db7ca0`, has the title go through all its outfits three
            // times, and load at once whatever is not there, while the game stands still.)
            let (a, b) = (AlignedZero32::default(), AlignedZero32::default());
            // (2: in place of all they wear.)
            if put_on(one.ped, &one.handle12b, 2, std::ptr::null(), &a, &b) != 0 {
                if let Some((colour, second)) = lookup_ped_hair_color_override(one.ped).filter(|c| c.0 != 0) {
                    let _ = apply_hair_color_direct_to_ped(base, rvas, one.ped, colour, second);
                }
                one.prev_state_to_release.into_iter().for_each(|before| let_go(before));
                worn(one.ped, one.state, one.is_stripped);
                dressed = true;
                continue;
            }
        }
        if one.ticks_left > 1 {
            one.ticks_left -= 1;
            if let Some(detail) = less_detail(one.ticks_left, one.handle12b[0x0a]) {
                one.handle12b[0x0a] = detail;
            }
            still.push_back(one);
        } else {
            // They keep what they had on.
            let_go(one.state);
            if let Some(before) = one.prev_state_to_release {
                worn(one.ped, before, one.is_stripped);
            }
            tracing::info!(target: "leonida_coop::meter", "online: another player's outfit did not load, and is not shown");
        }
    }
    if let Ok(mut queue) = COMPOSED_OUTFIT_QUEUE.try_lock() {
        // (Nothing was queued meanwhile: it is filled on this thread.)
        queue.append(&mut still);
        HAS_METAPED_WORK.store(!queue.is_empty(), Ordering::Release);
    }
}

/// What came of an outfit heard, in the log: how many pieces, and how many this game does not have. Which ones is nobody's
/// business.
fn say_outfit(pieces: usize, known: usize, put_together: bool) {
    let unknown = pieces.saturating_sub(known);
    let shown = if put_together { "asked of the title" } else { "not put together, they keep the one of their model" };
    tracing::info!(target: "leonida_coop::meter", "online: another player's outfit: {pieces} pieces, {unknown} not in this game; {shown}");
}

#[cfg(test)]
mod leonida_outfit_tests {
    use super::fake_title::{BASE, Kind, give_seating_part, remove, set_model, take_seating_part, title};
    use super::*;

    /// The outfits this title has loaded, by their first byte; what was put on whom; what was let go of; what was asked for.
    static LOADED: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    static PUT_ON: Mutex<Vec<(u64, u8)>> = Mutex::new(Vec::new());
    static LET_GO: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    static ASKED_FOR: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    /// How often the title was made to load all there is to load, at once.
    static STOOD_STILL: AtomicU32 = AtomicU32::new(0);
    /// With which details the title was asked whether it has one.
    static LOOKED_FOR: Mutex<Vec<u8>> = Mutex::new(Vec::new());

    extern "system" fn is_loaded(outfit: *const [u8; 12]) -> u8 {
        // SAFETY: what the step gives the title.
        let outfit = unsafe { *outfit };
        let mut looked_for = LOOKED_FOR.lock().unwrap();
        looked_for.push(outfit[0x0a]);
        looked_for.dedup();
        u8::from(LOADED.lock().unwrap().contains(&outfit[0]))
    }
    extern "system" fn put_on(ped: u64, outfit: *const [u8; 12], how: u8, _: *const u8, a: *const AlignedZero32, _: *const AlignedZero32) -> u8 {
        assert_eq!((how, a as usize % 16), (2, 0));
        // SAFETY: as above.
        PUT_ON.lock().unwrap().push((ped, unsafe { (*outfit)[0] }));
        1
    }
    extern "system" fn loads_all_now(_: *const [u8; 12]) {
        STOOD_STILL.fetch_add(1, Ordering::SeqCst);
    }
    extern "system" fn let_go(state: u32) {
        LET_GO.lock().unwrap().push(state);
    }
    extern "system" fn ask(
        made: *mut AlignedZero32, outfit: *const [u8; 12], _: u8, vector: *const AlignedZero32, a: *const AlignedZero32, b: *const AlignedZero32,
    ) {
        assert!([made.cast_const(), vector, a, b].iter().all(|at| *at as usize % 16 == 0), "this is where the game ended");
        // SAFETY: as above.
        ASKED_FOR.lock().unwrap().push(unsafe { (*outfit)[0x0a] });
    }
    extern "system" fn dressable(_number: u32) -> u64 {
        0x20_0000
    }
    extern "system" fn nothing() {}

    fn with_clothes(table: &RvaTable) -> RvaTable {
        let of = |f: *const ()| f as u64 - BASE;
        let none = of(nothing as *const ());
        RvaTable {
            fn_is_metaped_handle_loaded: of(is_loaded as *const ()),
            fn_apply_metaped_item_direct: of(put_on as *const ()),
            fn_pin_outfit_record: of(loads_all_now as *const ()),
            fn_metaped_composer_release: of(let_go as *const ()),
            fn_request_metaped_handle_stream: of(ask as *const ()),
            fn_get_ped_metaped_data: of(dressable as *const ()),
            g_metaped_composer_lock: none,
            fn_metaped_lock_acquire: none,
            fn_metaped_lock_release: none,
            fn_metaped_composer_alloc: none,
            fn_metaped_composer_clear: none,
            fn_metaped_composer_lookup: none,
            fn_metaped_composer_add_item: none,
            fn_metaped_composer_finalize: none,
            ..table.clone()
        }
    }

    fn heard(ped: u64, outfit: u8, state: u32, before: Option<u32>) {
        let mut handle12b = [0; 12];
        (handle12b[0], handle12b[0x0a]) = (outfit, 0x0f);
        COMPOSED_OUTFIT_QUEUE.lock().unwrap().push_back(QueuedComposedOutfit {
            ped,
            handle12b,
            state,
            prev_state_to_release: before,
            ticks_left: 96,
            is_stripped: false,
        });
        HAS_METAPED_WORK.store(true, Ordering::Release);
    }

    fn fresh() {
        COMPOSED_OUTFIT_QUEUE.lock().unwrap().clear();
        COMPOSED_STRIP_STATES.lock().unwrap().clear();
        COOP_TRANSITION_SETTLE_TICKS.store(0, Ordering::SeqCst);
        [&LOADED, &ASKED_FOR, &LOOKED_FOR].into_iter().for_each(|l| l.lock().unwrap().clear());
        PUT_ON.lock().unwrap().clear();
        LET_GO.lock().unwrap().clear();
        STOOD_STILL.store(0, Ordering::SeqCst);
    }
    fn taken<T>(from: &Mutex<Vec<T>>) -> Vec<T> {
        std::mem::take(&mut *from.lock().unwrap())
    }

    /// Wherever the program puts them: an address that is right by chance in this build says nothing of the next.
    #[test]
    fn what_the_title_reads_as_a_vector_is_on_sixteen_bytes_by_its_type() {
        fn all_of<A, B, C, D>(_: extern "system" fn(*mut A, *const [u8; 12], u8, *const B, *const C, *const D)) -> [usize; 4] {
            [std::mem::align_of::<A>(), std::mem::align_of::<B>(), std::mem::align_of::<C>(), std::mem::align_of::<D>()]
        }
        let load: LoadOutfit = ask;
        assert_eq!(all_of(load), [16; 4]);
    }

    #[test]
    fn the_others_wear_here_what_they_wear_there() {
        let t = title();
        let table = with_clothes(&t.table);
        fresh();
        let me = t.player([100.0, 100.0, 20.0]);
        let [friend, other, gone] = [(); 3].map(|()| t.make(Kind::Ped, [102.0, 100.0, 20.0]));
        [friend, other].into_iter().for_each(|ped| set_model(ped, 14));
        remove(gone);
        heard(friend, 1, 11, Some(10));
        heard(other, 2, 12, None);
        heard(gone, 1, 13, Some(9));
        heard(me, 1, 14, None);
        step_outfits(BASE, &table);
        // Not loaded yet; nobody dresses who is gone, or this player.
        assert!(taken(&PUT_ON).is_empty());
        assert_eq!(taken(&LET_GO), [13, 9, 14]);
        LOADED.lock().unwrap().extend([1, 2]);
        // The title is still making both.
        [friend, other].into_iter().for_each(take_seating_part);
        step_outfits(BASE, &table);
        assert!(taken(&PUT_ON).is_empty() && taken(&LET_GO).is_empty());
        [friend, other].into_iter().for_each(give_seating_part);
        step_outfits(BASE, &table);
        assert_eq!((taken(&PUT_ON), taken(&LET_GO)), (vec![(friend, 1)], vec![10]), "one an update, and the one before it goes");
        step_outfits(BASE, &table);
        assert_eq!(taken(&PUT_ON), [(other, 2)]);
        assert_eq!(*COMPOSED_STRIP_STATES.lock().unwrap(), [(friend, 11, false), (other, 12, false)]);
        assert_eq!(STOOD_STILL.load(Ordering::SeqCst), 0, "the game goes on meanwhile");
        assert!(!HAS_METAPED_WORK.load(Ordering::SeqCst), "nothing more to do");
        step_outfits(BASE, &table);
        assert!(taken(&PUT_ON).is_empty() && taken(&LET_GO).is_empty());
        fresh();
    }

    /// Not asked for again: each question is written down by the title, by its detail, and only the first is taken back with
    /// the recipe, which was then held for ever.
    #[test]
    fn an_outfit_that_does_not_come_is_waited_for_with_less_and_given_up() {
        let t = title();
        let table = with_clothes(&t.table);
        fresh();
        let friend = t.make(Kind::Ped, [102.0, 100.0, 20.0]);
        set_model(friend, 14);
        heard(friend, 1, 11, Some(10));
        // The title loads: that is no time to count.
        COOP_TRANSITION_SETTLE_TICKS.store(45, Ordering::SeqCst);
        (0..200).for_each(|_| step_outfits(BASE, &table));
        assert!(COMPOSED_OUTFIT_QUEUE.lock().unwrap().iter().all(|o| o.ticks_left == 96));
        COOP_TRANSITION_SETTLE_TICKS.store(0, Ordering::SeqCst);
        (0..96).for_each(|_| step_outfits(BASE, &table));
        assert_eq!((taken(&ASKED_FOR), taken(&LOOKED_FOR)), (vec![], vec![0x0f, 0x07, 0x03, 0x01]));
        assert_eq!((taken(&PUT_ON), taken(&LET_GO)), (vec![], vec![11]));
        // They keep the one before.
        assert_eq!(*COMPOSED_STRIP_STATES.lock().unwrap(), [(friend, 10, false)]);
        assert!(!HAS_METAPED_WORK.load(Ordering::SeqCst));
        fresh();
    }
}
