//! AMD's denoiser as its public header has it (`ffx_denoiser.h` 1.2.1): what makes its context, and one frame of it.

use std::ffi::c_void;

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use super::Frame;
use crate::ffx::{self, Header, Library, Resource};

const EFFECT: u64 = 0x0005_0000;
const CREATE: u64 = EFFECT | 0x01;
const DISPATCH: u64 = EFFECT | 0x41;
const DIRECT_DIFFUSE: u64 = EFFECT | 0x44;
const DIRECT_SPECULAR: u64 = EFFECT | 0x45;
/// `FFX_DENOISER_VERSION`.
const VERSION: u32 = (1 << 22) | (2 << 12) | 1;
/// `FFX_DENOISER_SIGNAL_DIRECT_DIFFUSE | FFX_DENOISER_SIGNAL_DIRECT_SPECULAR`.
const SIGNALS: u32 = (1 << 1) | (1 << 2);
/// `FfxApiDispatchDenoiserFlags`: no history, and the surfaces' colours given as they are (not their square roots).
const RESET: u32 = 1;
const LINEAR_ALBEDO: u32 = 2;

/// `ffxCreateContextDescDenoiser`.
#[repr(C)]
struct Create {
    header: Header,
    version: u32,
    size: [u32; 2],
    signals: u32,
    checkerboard: u32,
    flags: u32,
}

/// `ffxDispatchDescDenoiserDirectDiffuse` and `...DirectSpecular`.
#[repr(C)]
struct Signal {
    header: Header,
    input: Resource,
    output: Resource,
    origin: u32,
}

/// `ffxDispatchDescDenoiser`.
#[repr(C)]
struct Dispatch {
    header: Header,
    list: *mut c_void,
    depth: Resource,
    motion: Resource,
    normals: Resource,
    specular: Resource,
    diffuse: Resource,
    motion_scale: [f32; 3],
    jitter: [f32; 2],
    camera_delta: [f32; 3],
    view: [[f32; 4]; 4],
    projection: [[f32; 4]; 4],
    bounds: [f32; 2],
    size: [u32; 2],
    frame: u32,
    flags: u32,
}

const _: () = {
    assert!(size_of::<Create>() == 40);
    assert!(size_of::<Signal>() == 120);
    assert!(std::mem::offset_of!(Dispatch, motion_scale) == 264);
    assert!(std::mem::offset_of!(Dispatch, view) == 296);
    assert!(size_of::<Dispatch>() == 448);
};

/// Whether a denoiser of this name ("1.2.1") takes the descriptions above: 1.2 from its first correction on. A later
/// one may ask for more, and is not guessed at.
fn known(name: &str) -> bool {
    let version = name.split_whitespace().last().unwrap_or("").trim_start_matches('v');
    let mut parts = version.split('.').map(|part| part.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u32>());
    matches!((parts.next(), parts.next(), parts.next()), (Some(Ok(1)), Some(Ok(2)), Some(Ok(patch))) if patch >= 1)
}

/// The denoiser the runtime offers on this card, or why there is none.
pub(super) fn offered() -> Result<String, &'static str> {
    let all = ffx::versions(Library::Amd, CREATE);
    match all.first() {
        None => Err("AMD's runtime offers no denoiser here: its file amd_fidelityfx_denoiser_dx12.dll is missing, or the driver is too old"),
        Some((_, name)) if known(name) => Ok(name.clone()),
        Some(_) => Err("AMD's denoiser is of another version than 1.2.1"),
    }
}

/// The runtime's context.
pub(super) struct Model {
    handle: std::sync::Mutex<ffx::Context>,
}
// SAFETY: the runtime's handle, used under its lock.
unsafe impl Send for Model {}
// SAFETY: as above.
unsafe impl Sync for Model {}

impl Drop for Model {
    fn drop(&mut self) {
        let Some(api) = ffx::api(Library::Amd) else { return };
        let handle = self.handle.get_mut().unwrap_or_else(|e| e.into_inner());
        // SAFETY: a context the runtime made; the lists that named it have run (each held a share).
        unsafe { (api.destroy)(handle, std::ptr::null()) };
    }
}

impl Model {
    pub(super) fn new(size: [u32; 2]) -> Result<Model, String> {
        let api = ffx::api(Library::Amd).ok_or("AMD's runtime is not there")?;
        if ffx::device_removed() {
            return Err("the card is lost".into());
        }
        let mut backend = ffx::backend().ok_or("there is no device")?;
        let mut create = Create {
            header: Header { kind: CREATE, next: &mut backend.header },
            version: VERSION,
            size,
            signals: SIGNALS,
            checkerboard: 0,
            flags: 0,
        };
        let mut handle: ffx::Context = std::ptr::null_mut();
        // SAFETY: the runtime's call with a chain of our descriptions, alive for the call.
        let result = unsafe { (api.create)(&mut handle, &mut create.header, std::ptr::null()) };
        if result != ffx::OK || handle.is_null() {
            return Err(format!("AMD's runtime did not make the denoiser (its answer: {result})"));
        }
        Ok(Model { handle: std::sync::Mutex::new(handle) })
    }

    fn dispatch(&self, header: &Header) -> u32 {
        let Some(api) = ffx::api(Library::Amd) else { return ffx::ERROR };
        let mut handle = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: the runtime's context and a chain of live descriptions.
        unsafe { (api.dispatch)(&mut *handle, header) }
    }
}

/// What one frame gives the denoiser, each texture in the state [`super::pass::READ`], and where it writes.
pub(super) struct Given<'a> {
    pub(super) diffuse: &'a ID3D12Resource,
    pub(super) specular: &'a ID3D12Resource,
    pub(super) normals: &'a ID3D12Resource,
    pub(super) depth: &'a ID3D12Resource,
    pub(super) motion: &'a ID3D12Resource,
    pub(super) noisy: &'a [ID3D12Resource; 2],
    /// In unordered access.
    pub(super) clean: &'a [ID3D12Resource; 2],
}

/// Where the camera went: the one before's place less this one's.
fn went(now: &Frame, before: Option<&Frame>) -> [f32; 3] {
    let old = before.unwrap_or(now);
    std::array::from_fn(|i| old.position[i] - now.position[i])
}

fn flags(before: Option<&Frame>) -> u32 {
    LINEAR_ALBEDO | if before.is_none() { RESET } else { 0 }
}

/// Records the denoiser of `now` into `list`; its answer.
pub(super) fn record(model: &Model, list: *mut c_void, given: &Given<'_>, now: &Frame, before: Option<&Frame>) -> u32 {
    let read = |texture| ffx::resource(texture, ffx::STATE_COMPUTE_READ);
    let signal = |kind, i: usize| Signal {
        header: Header::new(kind),
        input: read(&given.noisy[i]),
        output: ffx::resource(&given.clean[i], ffx::STATE_UNORDERED_ACCESS),
        origin: 0,
    };
    let mut specular = signal(DIRECT_SPECULAR, 1);
    let mut diffuse = signal(DIRECT_DIFFUSE, 0);
    diffuse.header.next = &mut specular.header;
    let [view, projection] = now.matrices;
    let dispatch = Dispatch {
        header: Header { kind: DISPATCH, next: &mut diffuse.header },
        list,
        depth: read(given.depth),
        motion: read(given.motion),
        normals: read(given.normals),
        specular: read(given.specular),
        diffuse: read(given.diffuse),
        // The pass before wrote them as the shares of the picture the header asks for.
        motion_scale: [1.0; 3],
        jitter: now.jitter,
        camera_delta: went(now, before),
        view,
        projection,
        bounds: now.bounds,
        size: now.size,
        frame: now.serial,
        flags: flags(before),
    };
    model.dispatch(&dispatch.header)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_denoiser_the_descriptions_are_of_is_taken() {
        for name in ["1.2.1", "1.2.2", "1.2.1-beta", "v1.2.1", "Ray Regeneration 1.2.1"] {
            assert!(known(name), "{name}");
        }
        for name in ["1.2.0", "1.1.0", "1.0.0", "1.3.0", "2.0.0", "1.2", "", "?"] {
            assert!(!known(name), "{name}");
        }
    }

    #[test]
    fn the_first_frame_is_a_reset_and_the_next_one_says_where_the_camera_was() {
        let at = |position| Frame { position, ..super::super::tests::frame(1, 0.0) };
        let (before, now) = (at([1.0, 2.0, 3.0]), at([1.5, 2.0, 2.0]));
        assert_eq!((flags(None), flags(Some(&before))), (LINEAR_ALBEDO | RESET, LINEAR_ALBEDO));
        assert_eq!((went(&now, None), went(&now, Some(&before))), ([0.0; 3], [-0.5, 0.0, 1.0]));
    }
}
