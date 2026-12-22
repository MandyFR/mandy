// Leonida's part of the co-op engine's game-thread side, included into `hook.rs`: the title's update of one entity it has
// just made. Written for Leonida.
//
// The title brings its entities to the state asked of them with a group of some 600 tasks: one task of the frame starts it,
// a later one waits for it. A vehicle just made may be brought there at once, alone, with the same group, by the task that
// finishes the vehicles made (0xdcd840 in the image of 1.0.2.1), which may run between those two. That update then waits
// for the run under way. But a task does not start while one that uses the same data runs, and some of the group's use
// what the waiting one does: each waits for the other, and the main thread for both, for ever. The title also numbers the
// group's tasks anew before it waits, and one that ends in between reads a number of -1 (an access violation).
//
// Waiting better does not help, whoever does it, and the group may start just after a look at it. So, in a session, that
// update is always left out: the state asked for stays written in the entity, and the next run of the group brings it
// there. Those left out are followed until they have it, for the log to say so.

/// `(entities, entity, info)`: brings one entity up to date at once. Nothing reads what it returns.
type UpdateNow = extern "system" fn(u64, u64, u64) -> u64;

pub(crate) const UPDATE_ENTITY_NOW_PROLOGUE: PrologueKey<15> = PrologueKey::new("update_entity_now", 0x0187_0510_21f1_278b);
static UPDATE_NOW_HOOK: Mutex<Option<ActiveInlineHookN<15>>> = Mutex::new(None);
static UPDATE_NOW_TRAMP: AtomicUsize = AtomicUsize::new(0);

/// In an entity: its id, the state asked for and the one it has (two 16-bit numbers side by side).
const UPDATED_ID: usize = 0x9C;
const UPDATED_STATES: usize = 0xC0;
/// The entities followed at once, and the updates of the game after which one is said not to have come to its state.
const FOLLOWED: usize = 64;
const FOLLOWED_FOR: u64 = 600;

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
            tracing::debug!("online: no entity is updated alone in a session");
        }
    });
}

extern "system" fn update_entity_now_detour(entities: u64, entity: u64, info: u64) -> u64 {
    if crate::coop::is_active() {
        if let Some(seen) = updated_entity(entity as usize) {
            let mut left_out = UPDATES_LEFT_OUT.lock().unwrap_or_else(|e| e.into_inner());
            left_out.add(entity as usize, seen.id, MAIN_TICKS.load(Ordering::Relaxed));
        }
        return 0;
    }
    // SAFETY: set before the hook was placed, to the function as it was.
    let original: UpdateNow = unsafe { std::mem::transmute(UPDATE_NOW_TRAMP.load(Ordering::Acquire)) };
    original(entities, entity, info)
}

/// Looks at the entities left out, once an update of the game.
fn step_updates_left_out(tick: u64) {
    let mut left_out = UPDATES_LEFT_OUT.lock().unwrap_or_else(|e| e.into_inner());
    if left_out.waiting.is_empty() {
        return;
    }
    if left_out.look(tick, updated_entity) {
        let UpdatesLeftOut { waiting, asked, done, longest, gone, late, unseen } = &*left_out;
        let waiting = waiting.len();
        tracing::info!(
            "online: {asked} updates of one entity left to the title's next run so far: {done} done, {longest} updates of the \
             game later at most, {waiting} to come, {gone} gone before, {late} not done after {FOLLOWED_FOR}, \
             {unseen} not followed"
        );
    }
}

/// What an entity says of itself, if it can be read.
#[derive(Clone, Copy)]
struct UpdatedEntity {
    id: u32,
    has_its_state: bool,
}

fn updated_entity(entity: usize) -> Option<UpdatedEntity> {
    let id = trainer::safe_read::<u32>(entity + UPDATED_ID)?;
    let [asked, has] = trainer::safe_read::<[u16; 2]>(entity + UPDATED_STATES)?;
    Some(UpdatedEntity { id, has_its_state: asked == has })
}

static UPDATES_LEFT_OUT: Mutex<UpdatesLeftOut> = Mutex::new(UpdatesLeftOut::NONE);

/// The updates left out, and what became of them.
struct UpdatesLeftOut {
    /// Address, id, and the update of the game each was left out in.
    waiting: Vec<(usize, u32, u64)>,
    asked: u64,
    done: u64,
    longest: u64,
    gone: u64,
    late: u64,
    /// Those asked for with [`FOLLOWED`] followed already.
    unseen: u64,
}

impl UpdatesLeftOut {
    const NONE: Self = Self { waiting: Vec::new(), asked: 0, done: 0, longest: 0, gone: 0, late: 0, unseen: 0 };

    fn add(&mut self, entity: usize, id: u32, tick: u64) {
        self.asked += 1;
        if self.waiting.iter().any(|w| (w.0, w.1) == (entity, id)) {
            return;
        }
        if self.waiting.len() < FOLLOWED {
            self.waiting.push((entity, id, tick));
        } else {
            self.unseen += 1;
        }
    }

    /// Takes out those that have their state, are gone, or took too long. Whether that is to be told: at the first, the
    /// second, the fourth... that has it, and at each that took too long.
    fn look(&mut self, tick: u64, read: impl Fn(usize) -> Option<UpdatedEntity>) -> bool {
        let (done, late) = (self.done, self.late);
        let mut waiting = std::mem::take(&mut self.waiting);
        waiting.retain(|&(entity, id, since)| {
            let waited = tick.saturating_sub(since);
            match read(entity) {
                Some(e) if e.id == id && e.has_its_state => {
                    self.done += 1;
                    self.longest = self.longest.max(waited);
                }
                Some(e) if e.id == id && waited < FOLLOWED_FOR => return true,
                Some(e) if e.id == id => self.late += 1,
                _ => self.gone += 1,
            }
            false
        });
        self.waiting = waiting;
        self.late != late || self.done.checked_ilog2() != done.checked_ilog2()
    }
}

#[cfg(test)]
mod leonida_updates_tests {
    use super::*;

    #[test]
    fn an_entity_left_out_is_followed_until_it_has_its_state() {
        let mut l = UpdatesLeftOut::NONE;
        for (entity, tick) in [(0x1000, 10), (0x2000, 10), (0x2000, 11), (0x3000, 11), (0x4000, 11)] {
            l.add(entity, entity as u32, tick);
        }
        assert_eq!((l.asked, l.waiting.len()), (5, 4), "one asked for twice is followed once");
        let read = |has: &'static [usize]| {
            move |entity: usize| match entity {
                0x3000 => Some(UpdatedEntity { id: 7, has_its_state: true }), // another entity has its place
                _ => Some(UpdatedEntity { id: entity as u32, has_its_state: has.contains(&entity) }),
            }
        };
        assert!(l.look(12, read(&[0x1000])), "the first is told");
        assert_eq!((l.done, l.longest, l.gone, l.late, l.waiting.len()), (1, 2, 1, 0, 2));
        assert!(!l.look(13, read(&[])), "nothing new, nothing told");
        assert!(l.look(14, read(&[0x2000])));
        assert_eq!((l.done, l.longest, l.waiting.len()), (2, 4, 1));
        assert!(!l.look(610, read(&[])));
        assert!(l.look(611, read(&[])), "one that never comes to its state is told");
        assert_eq!((l.done, l.gone, l.late, l.waiting.len()), (2, 1, 1, 0));
        (0..FOLLOWED + 3).for_each(|i| l.add(0x1_0000 + i, 1, 700));
        assert_eq!((l.waiting.len(), l.unseen), (FOLLOWED, 3), "those past what is followed are counted");
    }

    #[test]
    fn the_states_are_read_side_by_side_and_no_memory_is_no_entity() {
        let mut entity = [0u8; 0x100];
        entity[UPDATED_ID] = 9;
        entity[UPDATED_STATES] = 0xC;
        let seen = |entity: &[u8]| updated_entity(entity.as_ptr() as usize).map(|e| (e.id, e.has_its_state));
        assert_eq!(seen(&entity), Some((9, false)));
        entity[UPDATED_STATES + 2] = 0xC;
        assert_eq!(seen(&entity), Some((9, true)));
        assert!(updated_entity(0).is_none());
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
