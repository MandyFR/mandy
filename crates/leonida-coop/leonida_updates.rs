// Leonida's part of the co-op engine's game-thread side, included into `hook.rs`: the title's update of one entity it has
// just made. Written for Leonida.
//
// The title brings its entities up to date with a group of some 600 tasks: one task of the frame starts it, a later one
// waits for it. A vehicle just made may be brought up to date at once, alone, with the same group, by the task that
// finishes the vehicles made (0xdcd840 in the image of 1.0.2.1), which may run between those two. That update then waits
// for the run under way. But a task does not start while one that uses the same data runs, and some of the group's use
// what the waiting one does: each waits for the other, and the main thread for both, for ever. The title also numbers the
// group's tasks anew before it waits, and one that ends in between reads a number of -1 (an access violation).
//
// Waiting better does not help, whoever does it. So, in a session, that update is left out while the group runs: the
// entity is still marked as not up to date.

/// `(entities, entity, info)`: brings one entity up to date at once. Nothing reads what it returns.
type UpdateNow = extern "system" fn(u64, u64, u64) -> u64;

pub(crate) const UPDATE_ENTITY_NOW_PROLOGUE: PrologueKey<15> = PrologueKey::new("update_entity_now", 0x0187_0510_21f1_278b);
static UPDATE_NOW_HOOK: Mutex<Option<ActiveInlineHookN<15>>> = Mutex::new(None);
static UPDATE_NOW_TRAMP: AtomicUsize = AtomicUsize::new(0);
/// The updates left out.
static UPDATES_LEFT_OUT: AtomicU64 = AtomicU64::new(0);

/// In what the update takes first, the group of tasks; in the group, the tasks left to run (0: it is not running).
const UPDATE_GROUP: usize = 0x3960;
const GROUP_LEFT: usize = 0x48;

/// Hooks that update, at the first step of a session; `LEONIDA_ONLINE_FORCED_UPDATES=1` leaves it as the title has it.
fn ensure_update_entity_now_hook(base: u64, rvas: &RvaTable) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if std::env::var("LEONIDA_ONLINE_FORCED_UPDATES").is_ok_and(|v| v.trim() == "1") {
            tracing::info!("online: the update of one entity is left as the title has it (LEONIDA_ONLINE_FORCED_UPDATES=1)");
            return;
        }
        let rva = rvas.leonida_rva("update_entity_now");
        if rva == 0 {
            return;
        }
        let mut slot = UPDATE_NOW_HOOK.lock().unwrap_or_else(|e| e.into_inner());
        let detour = update_entity_now_detour as *const () as usize;
        let at = (base + rva) as usize;
        if install_inline_hook_n(at, &UPDATE_ENTITY_NOW_PROLOGUE, detour, &mut slot, &UPDATE_NOW_TRAMP).is_ok() {
            tracing::debug!("online: no update of one entity while they are all updated");
        }
    });
}

extern "system" fn update_entity_now_detour(entities: u64, entity: u64, info: u64) -> u64 {
    if crate::coop::is_active() && entities_are_updated_now(entities as usize) {
        let n = UPDATES_LEFT_OUT.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_power_of_two() {
            tracing::info!("online: {n} updates of one entity left out so far, as they were all being updated");
        }
        return 0;
    }
    // SAFETY: set before the hook was placed, to the function as it was.
    let original: UpdateNow = unsafe { std::mem::transmute(UPDATE_NOW_TRAMP.load(Ordering::Acquire)) };
    original(entities, entity, info)
}

/// Whether the group of `entities` is running.
fn entities_are_updated_now(entities: usize) -> bool {
    trainer::safe_read::<usize>(entities + UPDATE_GROUP)
        .filter(|&group| group > 0x10000)
        .and_then(|group| trainer::safe_read::<u32>(group + GROUP_LEFT))
        .is_some_and(|left| left != 0)
}

#[cfg(test)]
mod leonida_updates_tests {
    use super::*;

    #[test]
    fn a_group_runs_while_it_has_tasks_left() {
        let mut group = [0u32; 32];
        let mut entities = vec![0usize; 0x4000 / 8];
        let mut running = |group_at: usize, left: u32| {
            group[GROUP_LEFT / 4] = left;
            entities[UPDATE_GROUP / 8] = if group_at == 1 { group.as_ptr() as usize } else { group_at };
            entities_are_updated_now(entities.as_ptr() as usize)
        };
        // Tasks left, with and without somebody waiting for them; none; no group yet, or no memory there.
        assert_eq!([running(1, 617), running(1, 0x8000_0001), running(1, 0)], [true, true, false]);
        assert_eq!([running(0, 617), running(0x7FFF_FFFF_0000, 617)], [false, false]);
        assert!(!entities_are_updated_now(0));
    }

    /// The place in the player's title: `LEONIDA_TITLE_EXE` names it (it is only read).
    #[test]
    #[ignore = "reads the player's own copy of the title"]
    fn the_title_has_the_function_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let rva = RvaTable::leonida_embedded().leonida_rva("update_entity_now");
        assert_eq!(place_hook_tests::in_file(&file, rva, &UPDATE_ENTITY_NOW_PROLOGUE), Ok(()));
    }
}
