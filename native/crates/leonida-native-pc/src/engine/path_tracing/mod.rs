//! The engine's side of light by rays (`render/path_tracing`): two targets of its kind, one for the light from other surfaces and one for the sun's
//! shadow, that its lighting is given in place of its own where they were filled, and what the rays need of the frame: the camera, the scene, the sun.
//! Put in place only at a start with the setting on: the game's program is as it was otherwise. From an earlier port (origin: NOTICE.md).

mod hooks;
mod plants;
mod scene;
mod sites;
#[cfg(test)]
mod tests;

use super::{image, patch_pair::SavedPatch};
use crate::render::path_tracing as traced;
use crate::title::get as read;
use sites::*;
use std::sync::OnceLock;

/// What each part of the scene's structures is made of, in the engine's memory. The renderer finds out where that is on the card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Hits {
    pub(crate) epoch: u64,
    pub(crate) roots: [u64; 2],
    pub(crate) records: u64,
    pub(crate) bytes: u64,
    pub(crate) count: u16,
    pub(crate) ring: u32,
}

/// The light of the sky that casts shadows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct KeyLight {
    /// Towards it, with z up.
    pub(crate) direction: [f32; 3],
    pub(crate) radiance: [f32; 3],
    pub(crate) is_sun: bool,
}

/// The two structures of the scene, near and far.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Scene {
    pub(crate) handles: [u64; 2],
    pub(crate) roots: [u64; 2],
    pub(crate) near_radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Camera {
    pub(crate) matrix: [[f32; 4]; 4],
    pub(crate) near: f32,
    pub(crate) far: f32,
    pub(crate) fov_degrees: f32,
    pub(crate) aspect: f32,
}

/// The buffer with the picture's exposure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Exposure {
    pub(crate) view: u64,
    pub(crate) bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub(crate) viewport: u32,
    /// Counts the pictures.
    pub(crate) serial: u64,
    pub(crate) jitter: [f32; 2],
    pub(crate) size: [u32; 2],
    pub(crate) camera: Camera,
    pub(crate) key: Option<KeyLight>,
    pub(crate) scene: Option<Scene>,
    pub(crate) hits: Option<Hits>,
    pub(crate) exposure: Option<Exposure>,
}

/// One of the two targets is to be filled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lighting {
    pub(crate) frame: Frame,
    /// The objects of the depth, the way surfaces face, the engine's own light and ours.
    pub(crate) ids: [usize; 4],
    /// The views of the last two.
    pub(crate) views: [u64; 2],
    pub(crate) is_sun: bool,
}

/// What the frame's passes want.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Wants {
    /// The light from other surfaces, the sun's shadow.
    pub(crate) lighting: [bool; 2],
    pub(crate) hits: bool,
    pub(crate) exposure: bool,
}

/// Where the program is mapped, once the hooks are in place.
static BASE: OnceLock<usize> = OnceLock::new();

fn base() -> usize {
    // (Only the hooks ask, and those are called after that.)
    BASE.get().copied().expect("the hooks are in place")
}

unsafe fn global(rva: usize) -> usize {
    // SAFETY: the caller's: a variable of the engine's.
    unsafe { read(base() + rva) }
}

unsafe fn call(rva: usize) {
    // SAFETY: the caller's: a function of the engine's that takes nothing.
    let original: unsafe extern "system" fn() = unsafe { std::mem::transmute(base() + rva) };
    unsafe { original() };
}

/// Five bytes of the program that change: a call or a jump that comes to us, or (without a hook) the number of [`KEPT_FLAGS`].
#[derive(Clone, Copy)]
struct Edit {
    at: usize,
    old: [u8; 5],
    hook: usize,
}

/// `mov ecx, 0x550046`: until where in the frame the texture with the surfaces' kinds keeps its memory. With nought it has memory of its own, for
/// the sun's shadow reads it later than the engine does.
const KEPT_FLAGS: (usize, [u8; 5]) = (0xCD_17A0, [0xb9, 0x46, 0, 0x55, 0]);

impl Edit {
    fn branch(at: usize, to: usize, hook: usize, opcode: u8) -> Self {
        let mut old = [opcode; 5];
        old[1..].copy_from_slice(&(to as i32 - at as i32 - 5).to_le_bytes());
        Self { at, old, hook }
    }

    unsafe fn apply(self, base: usize) -> Result<(), String> {
        let at = base + self.at;
        // SAFETY: the caller has compared all of them; nothing of the program runs yet.
        unsafe {
            match self.old[0] {
                0xe8 => leonida_native_loader::call_site(at, &self.old, self.hook),
                0xe9 => leonida_native_loader::jmp_site(at, &self.old, self.hook),
                _ => leonida_native_loader::patch(at, &self.old, &[0xb9, 0, 0, 0, 0]),
            }
        }
        .map_err(|e| e.to_string())
    }
}

#[rustfmt::skip]
fn edits() -> [Edit; 10] {
    let call = |at, to, hook| Edit::branch(at, to, hook, 0xe8);
    [
        Edit::branch(0x356_3140, CREATE_GUIDES, hooks::create as *const () as usize, 0xe9),
        call(0x56F_EF0C, CREATE_GUIDES, hooks::create as *const () as usize),
        call(0x355_CB6E, DESTROY_GUIDES, hooks::destroy as *const () as usize),
        call(0x28E_F664, CLIP_JITTER, hooks::jitter as *const () as usize),
        call(0x15B_6596, LIGHTING, hooks::lighting as *const () as usize),
        call(0x20_667B, INDIRECT_VIEW, hooks::indirect_view as *const () as usize),
        call(0x35D_B817, INDIRECT_VIEW, hooks::indirect_transition as *const () as usize),
        call(0x1D_9615, SUN_BIND, hooks::sun_bind as *const () as usize),
        call(0x35D_BF42, SUN_TARGET, hooks::sun_target as *const () as usize),
        Edit { at: KEPT_FLAGS.0, old: KEPT_FLAGS.1, hook: 0 },
    ]
}

/// The first place where the program is not what is expected.
fn mismatch(edits: &[Edit], mut matches: impl FnMut(usize, &[u8]) -> bool) -> Option<usize> {
    GUARDS.iter().copied().chain(edits.iter().map(|e| (e.at, e.old.as_slice()))).find_map(|(rva, code)| (!matches(rva, code)).then_some(rva))
}

/// All of them, or none: `Ok(false)`: the program is as it was.
///
/// # Safety
/// As [`install`].
unsafe fn apply_all(base: usize, edits: &[Edit], mut write: impl FnMut(Edit) -> Result<(), String>) -> Result<bool, String> {
    if let Some(rva) = mismatch(edits, |rva, code| image::matches(base, rva, code)) {
        tracing::warn!("path tracing: the program is another at +{rva:#x}; it stays as it is");
        return Ok(false);
    }
    for (i, &edit) in edits.iter().enumerate() {
        let Err(why) = write(edit) else { continue };
        tracing::warn!("path tracing: +{:#x}: {why}; all is put back", edit.at);
        let mut failed = None;
        for prior in edits[..i].iter().rev() {
            // SAFETY: it was written just now, and nothing of the program runs.
            if let Err(why) = unsafe { SavedPatch { addr: base + prior.at, orig: prior.old.to_vec() }.restore() } {
                failed = Some(format!("path tracing: +{:#x} cannot be put back: {why}", prior.at));
            }
        }
        return failed.map_or(Ok(false), Err);
    }
    Ok(true)
}

/// Whether the hooks are in place now. An error: the program is half changed and must not run.
///
/// # Safety
/// The program of this build ([`crate::title::BUILD`]) is mapped at `base`, nothing of it runs yet, and the renderer has not taken its functions:
/// their first bytes are compared too.
pub(crate) unsafe fn install(base: usize) -> Result<bool, String> {
    if crate::title::BUILD != image::BUILD || base == 0 || BASE.get().is_some() {
        return Ok(false);
    }
    // SAFETY: by contract.
    if !unsafe { apply_all(base, &edits(), |edit| edit.apply(base)) }? {
        return Ok(false);
    }
    BASE.set(base).map_err(|_| "path tracing: put in place twice")?;
    // SAFETY: by contract.
    unsafe { plants::install(base) };
    tracing::info!("path tracing: the engine asks for its light");
    Ok(true)
}
