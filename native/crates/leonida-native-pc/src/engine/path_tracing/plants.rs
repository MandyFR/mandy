//! Plants in the scene for the rays, while the sun's shadow is traced: all of them, where the engine leaves out those of a cell that is small from
//! where the camera is, and those within 48 metres as the wind bends them. The engine copies what it is asked for into the scene each time it fills it;
//! the three numbers go in right before. From an earlier port (origin: NOTICE.md).
//!
//! A thing of its own: without it the shadows of bushes and ferns are the few the engine has.
use super::{base, image, read, sites::MAIN_SCENE, traced};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

const CALLED: usize = 0x16E_FAB6;
const FILL: usize = 0x326_1FD0;
const CALL: [u8; 5] = [0xe8, 0x15, 0x25, 0xb7, 0x01];
const ENTRY: [u8; 16] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xec, 0xf8];

/// The scene's settings as they are asked for, and as they are in use.
const ASKED: usize = 0x140;
const USED: usize = 0x2b0;

static CHANGED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Plants {
    wind: u8,
    /// How far from the camera the wind bends them, in metres.
    reach: f32,
    /// How large a cell of them has to be.
    cell: f32,
}

const ALL: Plants = Plants { wind: 1, reach: 48.0, cell: 0.0 };

impl Plants {
    /// # Safety
    /// `settings` is a block of the scene's.
    unsafe fn of(settings: usize) -> Self {
        // SAFETY: by contract.
        unsafe { Self { wind: read(settings + 0x44), reach: read(settings + 0x48), cell: read(settings + 0x4c) } }
    }

    /// # Safety
    /// As [`Self::of`], and nobody else has it.
    unsafe fn put(self, settings: usize) {
        // SAFETY: by contract.
        unsafe {
            crate::title::put(settings + 0x44, self.wind);
            crate::title::put(settings + 0x48, self.reach);
            crate::title::put(settings + 0x4c, self.cell);
        }
    }
}

/// # Safety
/// `scene` is the engine's, which is about to be filled by this thread.
unsafe fn shape(scene: usize, all: bool) {
    // SAFETY: by contract.
    unsafe { if all { ALL } else { Plants::of(scene + ASKED) }.put(scene + USED) };
}

unsafe extern "system" fn fill(scene: usize) {
    // SAFETY: the call this took the place of, with what it was given.
    unsafe {
        if scene != 0 && scene == read::<usize>(base() + MAIN_SCENE) {
            let all = traced::wants_plants();
            if CHANGED.swap(all, Relaxed) || all {
                shape(scene, all);
            }
        }
        let original: unsafe extern "system" fn(usize) = std::mem::transmute(base() + FILL);
        original(scene);
    }
}

/// # Safety
/// As [`super::install`], which has been.
pub(super) unsafe fn install(base: usize) {
    if !(image::matches(base, CALLED, &CALL) && image::matches(base, FILL, &ENTRY)) {
        tracing::warn!("path tracing: the program is another where its scene is filled: plants stay as they are");
        return;
    }
    // SAFETY: by contract; the call is the one that is expected, and the hook has its signature.
    if let Err(why) = unsafe { leonida_native_loader::call_site(base + CALLED, &CALL, fill as *const () as usize) } {
        tracing::warn!("path tracing: plants stay as they are: {why}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_call_goes_where_it_is_said_to() {
        assert_eq!((CALLED + 5).wrapping_add_signed(i32::from_le_bytes(CALL[1..].try_into().unwrap()) as isize), FILL);
    }

    #[test]
    fn plants_are_all_there_and_go_back_to_what_was_asked_for() {
        let mut scene = vec![0u64; 0x340 / 8];
        let at = scene.as_mut_ptr() as usize;
        let asked = Plants { wind: 0, reach: 12.5, cell: 2.25 };
        // SAFETY: a block of this test's with room for both.
        unsafe {
            asked.put(at + ASKED);
            shape(at, true);
            assert_eq!([Plants::of(at + USED), Plants::of(at + ASKED)], [ALL, asked]);
            shape(at, false);
            assert_eq!(Plants::of(at + USED), asked);
        }
    }
}
