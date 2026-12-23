// The map and the pause menu while friends are there, included into `hook.rs`. Written for Leonida; that these two can go
// without the stop they ask for was read in two other mods first (docs/credits.md).
//
// The title stops its world while anyone holds a stop: a small thing made by one function and given back to another. Its
// update step then ends before the one place where anything of a session is done (`Site::HookCall`), so that nothing was
// sent any more: the host on the map stood still at the others', with every car and passer-by of the streets, and after
// 20 s was gone. The thread that reads the packets speaks for a game that stands still (`leonida_halt.rs`), but the
// streets it cannot move. So the menu and the map are not given a stop while somebody else is there. Both look whether
// they have one before they give it back, and giving back none does nothing.
//
// In a mission or a scene, in a story and alone the title stops as it always did. Everything else that stops it (the
// window behind another one, a missing disc) asks elsewhere and is not touched.

/// The kind of stop a menu asks for.
const STOP_FOR_A_MENU: u8 = 1;
/// Where a page of the title has its name, and the map's.
const PAGE_NAME_AT: u64 = 0x18;
const THE_MAP: u32 = 0x8646_b488;
/// The updates' word that the world is not to stop is good for this long.
const WORD_IS_GOOD_MS: u64 = 1_000;

/// The title's function that makes a stop.
static MAKE_STOP: AtomicU64 = AtomicU64::new(0);
/// The last update in which the world was not to stop, by [`hook_monotonic_ms`]; 0: it may.
static GOES_ON_MS: AtomicU64 = AtomicU64::new(0);
/// A menu went without its stop, and the player was not told yet; how often it was so.
static WENT_ON: AtomicBool = AtomicBool::new(false);
static WENT_ON_TIMES: AtomicU32 = AtomicU32::new(0);
static STOP_HOOKS: Mutex<Vec<ActiveCamHook>> = Mutex::new(Vec::new());

fn is_fresh(word_ms: u64, now_ms: u64) -> bool {
    word_ms != 0 && now_ms.saturating_sub(word_ms) <= WORD_IS_GOOD_MS
}

/// The menu, or the map, asks for a stop of this `kind`: none (0) while the world is not to stop.
fn asks_for_a_stop(kind: u8, one_of_ours: bool) -> u64 {
    if one_of_ours && kind == STOP_FOR_A_MENU && is_fresh(GOES_ON_MS.load(Ordering::Acquire), hook_monotonic_ms()) {
        WENT_ON.store(true, Ordering::Release);
        WENT_ON_TIMES.fetch_add(1, Ordering::Relaxed);
        return 0;
    }
    // SAFETY: the title's own function, set before either call was made one of these; it takes the kind.
    let make: extern "system" fn(u8) -> u64 = unsafe { std::mem::transmute(MAKE_STOP.load(Ordering::Acquire) as usize) };
    make(kind)
}

extern "system" fn the_menu_asks(kind: u8) -> u64 {
    asks_for_a_stop(kind, true)
}

/// Every page that stops the world asks at one place: which one it is, the title has in `rsi` there.
#[unsafe(naked)]
extern "system" fn a_page_asks(kind: u8) -> u64 {
    core::arch::naked_asm!("mov rdx, rsi", "jmp {}", sym this_page_asks)
}

extern "system" fn this_page_asks(kind: u8, page: u64) -> u64 {
    asks_for_a_stop(kind, trainer::safe_read::<u32>((page + PAGE_NAME_AT) as usize) == Some(THE_MAP))
}

/// Makes the two calls ours, once, at the first step with somebody else there. `LEONIDA_ONLINE_PAUSE=1`: never.
fn ensure_stop_hooks(base: u64, rvas: &RvaTable) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if std::env::var("LEONIDA_ONLINE_PAUSE").is_ok_and(|v| v.trim() == "1") {
            tracing::info!("online: the map and the menu stop the game as alone (LEONIDA_ONLINE_PAUSE=1)");
            return;
        }
        let [make, menu, page] = STOP_PLACES.map(|name| rvas.leonida_rva(name));
        if make == 0 {
            return;
        }
        MAKE_STOP.store(base + make, Ordering::Release);
        let ours: [(&str, u64, usize); 2] = [
            ("the pause menu's stop", menu, the_menu_asks as *const () as usize),
            ("the map's stop", page, a_page_asks as *const () as usize),
        ];
        let mut hooks = STOP_HOOKS.lock().unwrap_or_else(|e| e.into_inner());
        for (name, at, ours) in ours.into_iter().filter(|o| o.1 != 0) {
            // (Refused where the code is not the call the table says.)
            hooks.extend(patch_tail_jump_callsite(name, (base + at) as usize, (base + make) as usize, ours));
        }
    });
}

/// The function that makes a stop, and the calls of it the menu and the pages have, in the address table.
const STOP_PLACES: [&str; 3] = ["make_pause_token", "pause_menu_token_callsite", "ui_page_token_callsite"];

/// Whether the world goes on behind the map and the menu, said anew at each update.
fn step_stops(base: u64, rvas: &RvaTable, tick: u64) {
    static IN_A_MISSION: AtomicBool = AtomicBool::new(false);
    if tick % 8 == 0 {
        IN_A_MISSION.store(is_real_active_mission_running(base, rvas), Ordering::Relaxed);
    }
    let goes_on = crate::coop::somebody_is_there()
        && !crate::guard::story()
        && !IN_A_MISSION.load(Ordering::Relaxed)
        && !is_any_cutscene_active_live(base, rvas);
    if goes_on {
        ensure_stop_hooks(base, rvas);
    }
    GOES_ON_MS.store(if goes_on { hook_monotonic_ms() } else { 0 }, Ordering::Release);
}

/// Whether the player is to be told that the game goes on behind the menu they opened: once a session.
pub fn leonida_world_went_on() -> bool {
    static TOLD: AtomicBool = AtomicBool::new(false);
    if !crate::coop::is_active() {
        TOLD.store(false, Ordering::Relaxed);
        WENT_ON.store(false, Ordering::Relaxed);
        return false;
    }
    WENT_ON.swap(false, Ordering::AcqRel) && !TOLD.swap(true, Ordering::Relaxed)
}

#[cfg(test)]
mod leonida_pause_tests {
    use super::*;

    extern "system" fn a_stop(kind: u8) -> u64 {
        0x5_0000 + u64::from(kind)
    }

    #[test]
    fn a_menu_goes_without_its_stop_only_while_the_updates_say_so() {
        assert!(is_fresh(5_000, 5_000) && is_fresh(5_000, 6_000) && !is_fresh(5_000, 6_001) && !is_fresh(0, 10));
        MAKE_STOP.store(a_stop as *const () as u64, Ordering::Release);
        GOES_ON_MS.store(0, Ordering::Release);
        assert_eq!(asks_for_a_stop(1, true), 0x5_0001);
        GOES_ON_MS.store(hook_monotonic_ms(), Ordering::Release);
        assert_eq!(the_menu_asks(1), 0);
        // Another kind, another page: as ever.
        assert_eq!((asks_for_a_stop(2, true), asks_for_a_stop(1, false)), (0x5_0002, 0x5_0001));
        let mut page = [0u32; 16];
        assert_eq!(this_page_asks(1, page.as_ptr() as u64), 0x5_0001);
        page[PAGE_NAME_AT as usize / 4] = THE_MAP;
        assert_eq!(this_page_asks(1, page.as_ptr() as u64), 0);
        GOES_ON_MS.store(0, Ordering::Release);
        assert_eq!(this_page_asks(1, page.as_ptr() as u64), 0x5_0001);
    }

    /// The calls in the player's title: `LEONIDA_TITLE_EXE` names it (it is only read).
    #[test]
    #[ignore = "reads the player's own copy of the title"]
    fn the_title_has_the_calls_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let table = RvaTable::leonida_embedded();
        let [make, menu, page] = STOP_PLACES.map(|name| table.leonida_rva(name));
        for at in [menu, page] {
            let call = place_hook_tests::bytes_in_file::<5>(&file, at).expect("in the file");
            let to = at as i64 + 5 + i64::from(i32::from_le_bytes([call[1], call[2], call[3], call[4]]));
            assert_eq!((call[0], to), (0xE8, make as i64));
        }
    }
}
