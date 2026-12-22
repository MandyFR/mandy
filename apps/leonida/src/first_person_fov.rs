//! The field of view of the title's first-person view (the `first_person_fov` option,
//! `LEONIDA_FIRST_PERSON_FOV`): at its default the title's own stays.
//!
//! Once a frame the title's camera thread has made its picks and hands the frame's camera on, with
//! its lens, the vertical angle in degrees. Right before, in first person, the lens is made wider or
//! narrower: by the same share of the picture for every lens, so that aiming and its zoom keep
//! theirs. Only the frame's own copy changes, so nothing builds up from one frame to the next.
//!
//! Left alone is all that is not the player's own first-person camera and it alone: another view, a
//! change from one camera to another, a mission's or a cutscene's camera, a scope or a phone with a
//! lens of its own, and a lens someone else has changed since the camera made it.
//!
//! Adapted from a GPL-3.0 port (see docs/credits.md).

use std::sync::OnceLock;

use leonida_game::hooks::FirstPersonLens;
use leonida_loader::callhook::{self, Regs};

/// The vertical angle of the title's first person, and the share of a 16:9 picture's width its height is.
const TITLE_LENS: f64 = 54.0;
const HEIGHT: f64 = 9.0 / 16.0;
/// The lenses the title takes when it copies a frame's camera.
const LENSES: std::ops::RangeInclusive<f32> = 1.0..=130.0;

struct At {
    base: usize,
    lens: FirstPersonLens,
}

static AT: OnceLock<At> = OnceLock::new();

/// The lens `title`, for a first person that sees `across` degrees of a 16:9 picture's width when its lens is the
/// title's usual one. `None` where either cannot be.
fn wider(title: f32, across: f32) -> Option<f32> {
    if !LENSES.contains(&title) || !(1.0..=170.0).contains(&across) {
        return None;
    }
    let half = |degrees: f64| (degrees.to_radians() / 2.0).tan();
    let share = half(f64::from(across)) * HEIGHT / half(TITLE_LENS);
    let lens = (2.0 * (half(f64::from(title)) * share).atan()).to_degrees() as f32;
    LENSES.contains(&lens).then_some(lens)
}

/// What the title's camera thread has picked for the frame.
#[derive(Clone, Copy, Debug)]
struct Picked {
    /// The player's own director of cameras, and the one picked, among how many.
    gameplay: usize,
    director: usize,
    directors: u32,
    /// The camera picked, among how many, and its class.
    camera: usize,
    cameras: u32,
    class: u32,
}

impl Picked {
    /// One camera of the player's own and nothing beside it.
    fn is_the_player_s(&self, classes: &[u32]) -> bool {
        self.directors == 1
            && self.gameplay != 0
            && self.director == self.gameplay
            && self.cameras == 1
            && self.camera != 0
            && classes.contains(&self.class)
    }
}

impl At {
    /// # Safety
    /// `at` is where this image has a value of this type.
    unsafe fn global<T: Copy>(&self, at: usize) -> T {
        // SAFETY: by the caller.
        unsafe { ((self.base + at) as *const T).read() }
    }

    /// The lens the player's first-person camera has made for the frame; `None` for any other camera. `view` is the
    /// title's object that holds the view mode, or 0.
    ///
    /// # Safety
    /// `picked` and `view` are the title's live objects, on its camera thread between its picks and their use.
    unsafe fn lens(&self, picked: &Picked, view: usize) -> Option<f32> {
        let l = &self.lens;
        if !picked.is_the_player_s(&l.classes) || view == 0 {
            return None;
        }
        let director = picked.director;
        // SAFETY: fields of the live director and of the live view object, by the caller.
        unsafe {
            let is = |object: usize, table: usize| (object as *const usize).read() == self.base + table;
            if !is(director, l.director_table) || !is(view, l.view_table) {
                return None;
            }
            // Its camera is the one picked, alone and not on its way to another; and the view the title is really
            // in, not the one asked for, is first person.
            let settled = ((director + l.state_at) as *const u32).read() == 1
                && ((director + l.blends_at) as *const u8).read() == 0
                && l.camera_at.iter().all(|at| ((director + at) as *const usize).read() == picked.camera);
            let first_person = ((view + l.view_mode_at) as *const u32).read() == 2;
            (settled && first_person).then(|| ((director + l.frame_in_director + l.lens_at) as *const f32).read())
        }
    }
}

/// Right before the title hands the frame's camera on: `regs.rcx` is the frame, on its caller's stack.
unsafe extern "C" fn handing_on(regs: *mut Regs) {
    let (Some(across), Some(at)) = (leonida_hle::firstperson::fov(), AT.get()) else { return };
    if !leonida_hle::firstperson::on() {
        return;
    }
    let l = &at.lens;
    // SAFETY: the thunk's saved registers, the last of them where the call's return address is.
    let (frame, stack) = unsafe { ((*regs).rcx as usize, &raw const (*regs).ret as usize + size_of::<u64>()) };
    if frame != stack + l.frame_at {
        return;
    }
    // SAFETY: the places of this exact image (`install`), on its camera thread, right after it wrote them.
    let (picked, view) = unsafe {
        let picked = Picked {
            gameplay: at.global(l.gameplay),
            director: at.global(l.director),
            directors: at.global(l.directors),
            camera: at.global(l.camera),
            cameras: at.global(l.cameras),
            class: at.global(l.class),
        };
        let view = std::mem::transmute::<usize, extern "C" fn() -> usize>(at.base + l.view_state);
        (picked, view())
    };
    // SAFETY: the title's live objects, as above.
    let Some(title) = (unsafe { at.lens(&picked, view) }) else { return };
    // SAFETY: the frame's lens, in the caller's own stack frame (checked above), which nothing else reads yet.
    let lens = unsafe { &mut *((frame + l.lens_at) as *mut f32) };
    // Another lens than the camera's was put there since: it stays.
    if lens.to_bits() == title.to_bits()
        && let Some(wider) = wider(title, across)
    {
        *lens = wider;
    }
}

/// Hooks the hand-over of the frame's camera in the image at `base`, if it is a build we have it for. Before the
/// title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let Some(lens) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.first_person_lens) else {
        tracing::warn!("hook: none for this build (the camera's hand-over): the first-person field of view does nothing");
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; reads of its code.
    if let Some((at, _)) = lens.code.iter().find(|(at, code)| unsafe { code.read(base + at) }.is_none()) {
        tracing::warn!("hook: the code at title+{at:#x} is not the one expected: the first-person field of view does nothing");
        return;
    }
    let call = lens.hand_over;
    let _ = AT.set(At { base, lens });
    // SAFETY: this exact image, where no title code runs yet; the call and its target are compared first, and the
    // thunk keeps the registers and the stack.
    match unsafe { callhook::redirect_call(base + call.rva, base + call.target, handing_on) } {
        Ok(()) => tracing::debug!("hook: the camera's hand-over at title+{:#x} (first-person field of view)", call.rva),
        Err(e) => tracing::warn!("hook: the camera's hand-over: {e}; the first-person field of view does nothing"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    fn table() -> FirstPersonLens {
        leonida_game::hooks::hooks(BUILD).and_then(|h| h.first_person_lens).expect("the build's entry")
    }

    fn picked() -> Picked {
        Picked { gameplay: 8, director: 8, directors: 1, camera: 16, cameras: 1, class: table().classes[0] }
    }

    #[test]
    fn a_picture_16_9_sees_what_was_asked_for_and_a_zoom_keeps_its_strength() {
        let half = |degrees: f32| f64::from(degrees).to_radians().mul_add(0.5, 0.0).tan();
        for across in (70..=120).step_by(5) {
            let across = across as f32;
            let lens = wider(54.0, across).expect("a lens");
            let seen = (2.0 * (half(lens) / HEIGHT).atan()).to_degrees();
            assert!((seen - f64::from(across)).abs() < 1e-3, "{across}: {seen}");
            let zoomed = wider(27.0, across).expect("a lens");
            assert!((half(zoomed) / half(lens) - half(27.0) / half(54.0)).abs() < 1e-5);
        }
    }

    #[test]
    fn a_lens_that_cannot_be_is_left() {
        for title in [0.0, -1.0, 131.0, f32::NAN, f32::INFINITY] {
            assert_eq!(wider(title, 90.0), None, "{title}");
        }
        for across in [0.0, 180.0, f32::NAN, f32::INFINITY] {
            assert_eq!(wider(54.0, across), None, "{across}");
        }
        assert_eq!(wider(130.0, 120.0), None, "wider than the title takes");
    }

    #[test]
    fn only_the_player_s_camera_alone() {
        let classes = table().classes;
        let p = picked();
        assert!(classes.iter().all(|&class| Picked { class, ..p }.is_the_player_s(&classes)));
        for other in [
            Picked { director: 24, ..p },
            Picked { gameplay: 0, director: 0, ..p },
            Picked { directors: 2, ..p },
            Picked { camera: 0, ..p },
            Picked { cameras: 2, ..p },
            Picked { class: 0, ..p },
        ] {
            assert!(!other.is_the_player_s(&classes), "{other:?}");
        }
    }

    #[test]
    fn the_lens_is_read_from_a_settled_first_person_camera() {
        let l = table();
        let at = At { base: 0, lens: l };
        let mut director = vec![0u64; 0x1000 / 8];
        let mut view = vec![0u64; 0x100 / 8];
        director[0] = l.director_table as u64;
        director[l.state_at / 8] = 1;
        for at in l.camera_at {
            director[at / 8] = picked().camera as u64;
        }
        director[(l.frame_in_director + l.lens_at) / 8] = u64::from(54.0f32.to_bits());
        view[0] = l.view_table as u64;
        view[l.view_mode_at / 8] = 2;
        let read = |director: &[u64], view: &[u64]| {
            let address = director.as_ptr() as usize;
            let p = Picked { gameplay: address, director: address, ..picked() };
            // SAFETY: local memory as long as the fields read.
            unsafe { at.lens(&p, view.as_ptr() as usize) }
        };
        assert_eq!(read(&director, &view), Some(54.0));
        for at in [0, l.state_at, l.camera_at[0], l.camera_at[1]] {
            let mut other = director.clone();
            other[at / 8] = 0;
            assert_eq!(read(&other, &view), None, "{at:#x}");
        }
        for (at, value) in [(0, 0), (l.view_mode_at, 0), (l.view_mode_at, 1), (l.view_mode_at, 3)] {
            let mut other = view.clone();
            other[at / 8] = value;
            assert_eq!(read(&director, &other), None, "{at:#x} {value}");
        }
        // SAFETY: nothing is read without a view.
        assert_eq!(unsafe { at.lens(&picked(), 0) }, None);
    }

    /// The places named in the table are the ones in the player's own copy, where there is one.
    #[test]
    fn the_player_s_copy_has_the_code() {
        let Some(file) = leonida_core::title_code::player_copy() else {
            eprintln!("SKIP: no copy of the game (LEONIDA_GAME_DIR)");
            return;
        };
        let l = table();
        for (at, code) in l.code {
            let found = leonida_core::title_code::in_file(&file, at, code.length()).expect("in the image");
            assert!(code.is(found), "title+{at:#x}");
        }
        let call = leonida_core::title_code::in_file(&file, l.hand_over.rva, 5).expect("in the image");
        assert!(callhook::is_call_to(call, l.hand_over.rva, l.hand_over.target));
    }
}
