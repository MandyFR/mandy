//! The title's own word on its streamed textures, counted (`LEONIDA_TEX_EVENTS=check`, off by default): phase 0 of
//! texture events. Two functions of the title's mip streaming are wrapped, nothing else changes: the one that adds a
//! texture's level change (a load or a drop) to a streaming job, and the one that gives a stream handle back. Each
//! counts and calls the function as it was. `leonida_gpu::texcheck` sets these counts beside the bytes of texture
//! memory the layer reads to find changes, to measure how much of that reading falls in stretches where the title
//! changed nothing.
//!
//! Only offsets and short entry bytes of the 1.0.2.1 build are here (asset policy); each is compared before it is
//! written, and a hook that is not placed leaves the counts at zero (said once in the log).

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

/// `LEONIDA_TEX_EVENTS=check`: the title's texture streaming events are counted; nothing else changes.
pub const TEX_EVENTS_ENV: &str = "LEONIDA_TEX_EVENTS";

/// Adds one texture's level change to a streaming job (four register arguments; 0 added, 1 the job's page budget
/// passed, 2 its ring full): `push r15; push r14; push r13`.
const ADD_LEVELS: usize = 0xF_CFB0;
const ADD_LEVELS_ENTRY: [u8; 6] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55];
/// Gives a stream handle back (one argument, the handle's address): `push rsi; sub rsp, 20h`.
const RELEASE: usize = 0x4E3_AF50;
const RELEASE_ENTRY: [u8; 5] = [0x56, 0x48, 0x83, 0xEC, 0x20];

static ADD_LEVELS_AS_WAS: AtomicUsize = AtomicUsize::new(0);
static RELEASE_AS_WAS: AtomicUsize = AtomicUsize::new(0);
static ON: AtomicBool = AtomicBool::new(false);
/// Level changes added to a job, refused ones, and handles given back.
static ADDED: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);
static RELEASED: AtomicU64 = AtomicU64::new(0);

/// Whether [`TEX_EVENTS_ENV`]'s value asks for the check: `check`.
pub fn asked(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim().eq_ignore_ascii_case("check"))
}

/// Whether the hooks are placed.
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// The title's texture events so far: level changes added to a job, refused, and stream handles given back.
pub fn counts() -> (u64, u64, u64) {
    (ADDED.load(Ordering::Relaxed), REFUSED.load(Ordering::Relaxed), RELEASED.load(Ordering::Relaxed))
}

extern "system" fn levels_added(job: u64, texture: u64, target: u64, priority: u64) -> u64 {
    // SAFETY: the function as it was, stored before the detour was written.
    let original: extern "system" fn(u64, u64, u64, u64) -> u64 =
        unsafe { std::mem::transmute(ADD_LEVELS_AS_WAS.load(Ordering::Acquire)) };
    let outcome = original(job, texture, target, priority);
    if outcome as u32 == 0 {
        ADDED.fetch_add(1, Ordering::Relaxed);
    } else {
        REFUSED.fetch_add(1, Ordering::Relaxed);
    }
    outcome
}

extern "system" fn handle_released(handle: u64) -> u64 {
    // SAFETY: the function as it was, stored before the detour was written.
    let original: extern "system" fn(u64) -> u64 =
        unsafe { std::mem::transmute(RELEASE_AS_WAS.load(Ordering::Acquire)) };
    // SAFETY: the title's handle, alive through its own call; a live one has its low 29 bits set.
    if handle != 0 && unsafe { (handle as *const u32).read_unaligned() } & 0x1FFF_FFFF != 0 {
        RELEASED.fetch_add(1, Ordering::Relaxed);
    }
    original(handle)
}

/// Places both hooks in the image at `base` whose original BLAKE3 is `hash`, when [`TEX_EVENTS_ENV`] asks; whether
/// both are placed.
///
/// # Safety
/// `base` is the mapped title executable whose original BLAKE3 is `hash`, and no title code runs yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !asked(std::env::var(TEX_EVENTS_ENV).ok().as_deref()) || !crate::hooks::is_build_1_0_2_1(hash) {
        return false;
    }
    // Under `LEONIDA_EVENT_MEMORY` the two entries are the event memory's mip counts' (diagnostics builds, in the
    // application): one detour per entry, so these are not placed.
    if crate::heap_events::asked() {
        tracing::info!("{TEX_EVENTS_ENV}: not placed: the event memory's mip counts take the two entries ({})", crate::heap_events::EVENT_MEMORY_ENV);
        return false;
    }
    // SAFETY: the build's image, compared first by `detour`; no title code runs yet.
    if let Err(e) = unsafe {
        crate::detour::detour(base + ADD_LEVELS, &ADD_LEVELS_ENTRY, &[], levels_added as *const () as usize, &ADD_LEVELS_AS_WAS)
    } {
        tracing::warn!("{TEX_EVENTS_ENV}: hook the streaming job's level change at title+{ADD_LEVELS:#x} not placed: {e}");
        return false;
    }
    // SAFETY: as above.
    if let Err(e) = unsafe {
        crate::detour::detour(base + RELEASE, &RELEASE_ENTRY, &[], handle_released as *const () as usize, &RELEASE_AS_WAS)
    } {
        tracing::warn!("{TEX_EVENTS_ENV}: hook the stream handle's release at title+{RELEASE:#x} not placed: {e}");
        return false;
    }
    ON.store(true, Ordering::Relaxed);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_check_asks() {
        assert!(!asked(None));
        assert!(!asked(Some("1")));
        assert!(asked(Some(" check")));
        assert!(asked(Some("CHECK")));
    }

    #[test]
    fn the_entries_are_short() {
        assert!((5..=16).contains(&ADD_LEVELS_ENTRY.len()));
        assert!((5..=16).contains(&RELEASE_ENTRY.len()));
    }

    #[test]
    fn nothing_is_placed_for_another_build() {
        let other = blake3::hash(b"another build");
        // SAFETY: refused before anything is read.
        assert!(!unsafe { place(0x1000, &other) });
        assert!(!on());
    }
}
