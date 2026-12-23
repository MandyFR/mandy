//! The online session's place in the title's update (`leonida_hle::online`): the one of the game
//! actions, inside the title's own deferred call, after its cheat input function.
//!
//! With the game actions on (the trainer menu, on at the start) their hook runs the session's step
//! too ([`super::frame_hook`]). Without them the title's call is untouched until the player hosts
//! or joins in F1; it is then made a call of [`update_hook`] while the title runs, in one exchange
//! of the 16 bytes that hold it (`leonida_loader::game_actions::install_live`).

use std::sync::{Arc, OnceLock, Weak};

use leonida_loader::LoadedImage;

use super::*;

/// The title's cheat input function and its deferred call, once this hook is in.
struct Update {
    cheats_update: unsafe extern "win64" fn(),
    defer: unsafe extern "win64" fn(u32, *const Closure),
}

static UPDATE: OnceLock<Update> = OnceLock::new();

/// Tells `leonida_hle::online` where the title is, whether it is the build the session's addresses
/// are for, and how to hook its update when asked. Reads and changes nothing of the title.
pub fn provide(hash: &str, image: &Arc<LoadedImage>) {
    let mapped = Arc::downgrade(image);
    leonida_hle::online::provide(leonida_hle::online::Title {
        base: image.base(),
        size: image.info().size_of_image as usize,
        known: hash == crate::hooks::RETAIL_BUILD,
        hook: Box::new(move || hook(&mapped)),
    });
}

/// Asked by one thread at a time, at the first session (`leonida_hle::online::go`), once more
/// after it failed.
fn hook(mapped: &Weak<LoadedImage>) -> Result<(), String> {
    if super::on() {
        return Ok(());
    }
    let image = mapped.upgrade().ok_or("the title is gone")?;
    // Before the call changes, so that no update finds the hook without the title's functions.
    let keep = |update: usize, defer: usize| {
        // SAFETY: the addresses of the title's functions, found by their patterns.
        let _ = UPDATE.set(unsafe {
            Update {
                cheats_update: std::mem::transmute::<usize, unsafe extern "win64" fn()>(update),
                defer: std::mem::transmute::<usize, unsafe extern "win64" fn(u32, *const Closure)>(
                    defer,
                ),
            }
        });
    };
    let to = update_hook as extern "win64" fn() as usize;
    // SAFETY: the mapped title image; the runtime's own hooks went into its code before it ran,
    // and `update_hook` is a function of this program, callable from any thread.
    unsafe { places::install_live(image.base(), image.info(), to, keep)? };
    say!("online         the title's update calls the session's step");
    Ok(())
}

/// The title's update step calls this in place of its cheat input function.
extern "win64" fn update_hook() {
    let Some(title) = UPDATE.get() else { return };
    // SAFETY: the title's own function, called where the title called it, with what it takes: nothing.
    unsafe { (title.cheats_update)() };
    static UPDATES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    leonida_loader::last_steps::update(UPDATES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1);
    if leonida_hle::online::wants_step() {
        let closure = Closure {
            data: TICKET.as_ptr().cast(),
            call: step,
            copy: copy_ticket,
            drop: drop_ticket,
        };
        // SAFETY: as in [`super::frame_hook`]: the title's deferred call, the cheats' queue and a
        // closure of four words it copies before it returns.
        unsafe { (title.defer)(places::CHEAT_QUEUE, &closure) };
    }
}

unsafe extern "win64" fn step(_ticket: *mut u32) {
    leonida_hle::online::step();
    leonida_loader::last_steps::at("the title's own work");
}
