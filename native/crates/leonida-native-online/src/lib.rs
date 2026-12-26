//! Playing together with this engine. **Nothing here runs yet**: no session can be asked for, no socket is open, and the game's code is as it was.
//!
//! What is here is the first thing a session needs: a turn at each of the game's updates, on the game's own thread, at the point of rest where the game runs
//! its own cheats. It is the place the usual engine has it too (`apps/leonida/src/game_actions/online.rs`), and none of the functions on the way is one this
//! engine has taken the place of. With the trainer on, that has the place already and passes the turn on ([`wants_step`], [`step`]); without it the game's
//! call is changed when the first session begins ([`hook`]), while the game runs, and never for who plays alone.
//!
//! What comes next: `crates/leonida-hle/src/online.rs` attached here, over the same session engine (`crates/leonida-coop`). The one address of its table that
//! this engine uses too, the update of the weather (`main_tick_orig_target`), is only looked at there to know the build by, at the place it is called from,
//! which nobody changes.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// A session as the game's update sees it.
pub struct Session {
    /// Whether it has something to do in this update. Asked in every one: a look at a number.
    pub wants: fn() -> bool,
    /// Its work of one update.
    pub step: fn(),
}

static SESSION: OnceLock<Session> = OnceLock::new();

/// There is one, from now on.
pub fn provide(session: Session) {
    let _ = SESSION.set(session);
}

pub fn wants_step() -> bool {
    SESSION.get().is_some_and(|s| (s.wants)())
}

/// Its turn. The game may run its update on one worker while another is still in ours: then this one has none.
pub fn step() {
    static BUSY: AtomicBool = AtomicBool::new(false);
    struct Over;
    impl Drop for Over {
        fn drop(&mut self) {
            BUSY.store(false, Ordering::Release);
        }
    }
    if wants_step() && !BUSY.swap(true, Ordering::AcqRel) {
        let _over = Over;
        if let Some(session) = SESSION.get() {
            (session.step)();
        }
    }
}

/// The game's deferred call takes four words: what the function is given, the function, how its argument is copied into the queue and how the copy goes.
#[repr(C)]
struct Closure {
    data: *mut u32,
    call: unsafe extern "win64" fn(*mut u32),
    copy: unsafe extern "win64" fn(*mut u32, *const u32),
    drop: unsafe extern "win64" fn(*mut u32),
}

/// The game's functions on the way: the one whose call becomes ours, and its deferred call.
struct Update {
    cheats: unsafe extern "win64" fn(),
    defer: unsafe extern "win64" fn(u32, *const Closure),
}

static UPDATE: OnceLock<Update> = OnceLock::new();

/// The game's update calls [`step`] from now on. Only for a game whose trainer is off, and once.
///
/// # Safety
/// `base` is the game's program that `info` describes, no other thread writes its code now.
pub unsafe fn hook(base: usize, info: &leonida_pe::ImageInfo) -> Result<(), String> {
    let found = |cheats: usize, defer: usize| {
        // SAFETY: the addresses of the game's functions, found by the shape of their code.
        let update = unsafe { Update { cheats: std::mem::transmute::<usize, unsafe extern "win64" fn()>(cheats), defer: std::mem::transmute::<usize, unsafe extern "win64" fn(u32, *const Closure)>(defer) } };
        let _ = UPDATE.set(update);
    };
    // SAFETY: the caller's promise; the hook is a function of this program, which stays.
    unsafe { leonida_loader::game_actions::install_live(base, info, updates as extern "win64" fn() as usize, found) }?;
    tracing::info!("online: the game's update has a place for a session");
    Ok(())
}

/// The game's update calls this in the place of its function for the cheats.
extern "win64" fn updates() {
    let Some(update) = UPDATE.get() else { return };
    // SAFETY: the game's own function, called where the game called it, with what it takes: nothing.
    unsafe { (update.cheats)() };
    if !wants_step() {
        return;
    }
    let closure = Closure { data: ARGUMENT.as_ptr(), call: turn, copy: copied, drop: nothing_to_drop };
    // SAFETY: the game's deferred call as its cheats use it: their queue, and four words it copies before it returns.
    unsafe { (update.defer)(leonida_loader::game_actions::CHEAT_QUEUE, &closure) };
}

unsafe extern "win64" fn turn(_: *mut u32) {
    // (Nothing of ours may unwind into the game.)
    if std::panic::catch_unwind(step).is_err() {
        tracing::error!("online: the session's turn failed");
    }
}

/// The function is given nothing it needs, but the queue copies a word, as with the cheats' own.
static ARGUMENT: AtomicU32 = AtomicU32::new(0);

unsafe extern "win64" fn copied(to: *mut u32, from: *const u32) {
    if !to.is_null() && !from.is_null() {
        // SAFETY: the queue's room for one entry, and the word above.
        unsafe { to.write_unaligned(from.read_unaligned()) };
    }
}

unsafe extern "win64" fn nothing_to_drop(_: *mut u32) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_has_a_turn_only_while_it_wants_one() {
        static TURNS: AtomicU32 = AtomicU32::new(0);
        static WANTS: AtomicBool = AtomicBool::new(false);
        step();
        assert!(!wants_step());
        let turn = || {
            // (Another worker's turn meanwhile is none.)
            step();
            TURNS.fetch_add(1, Ordering::Relaxed);
        };
        provide(Session { wants: || WANTS.load(Ordering::Relaxed), step: turn });
        step();
        assert_eq!(TURNS.load(Ordering::Relaxed), 0);
        WANTS.store(true, Ordering::Relaxed);
        [step, step].iter().for_each(|step| step());
        assert_eq!(TURNS.load(Ordering::Relaxed), 2);
    }
}
