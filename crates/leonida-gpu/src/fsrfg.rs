//! AMD FSR frame generation: the second of [`crate::dlssfg`]'s two
//! generators, through AMD's runtime ([`crate::ffx`]), which runs the newest
//! version the card has (FSR 4's frame generation on the cards that have
//! it, else FSR 3.1's frame interpolation). It generates one frame to each
//! of the title's.
//!
//! It is driven by hand (`frame-interpolation-api.md`, "Dispatch frame
//! generation"): AMD's replacement swap chain is not made, since
//! [`crate::dlssfg`] shows and paces the pictures itself (unless
//! `LEONIDA_FSR_FG_SWAPCHAIN=1` asks for that swap chain: [`crate::fsrsc`],
//! which configures and prepares the same context). The configuration
//! and the preparation name `FFX_FRAMEGENERATION_FLAG_NO_SWAPCHAIN_CONTEXT_NOTIFY`
//! (the generation has no flags), which keeps the
//! context off the swap chain, as AMD's sample does where it has no
//! replacement swap chain (`fsrapirendermodule.cpp`).
//!
//! A frame of the title's is given to it by three calls, in the order FSR 4
//! requires (`frame-interpolation-ml.md`, "Call order"), all recorded at the
//! title's present on [`crate::dlssfg`]'s list, on the graphics queue
//! (no asynchronous work): the configuration; the preparation, with the
//! frame's depth, motion vectors, jitter and camera, as the title gives
//! them to its own FidelityFX upscaler; and the generation, with the
//! title's picture in and the frame before it out. The three name one
//! frame number, one more than the last frame's: any other step, or a
//! reset, starts the generation anew.
//!
//! The context is not thread-safe (`frame-interpolation-api.md`, "Thread
//! safety"): it is made, used and destroyed under [`crate::dlssfg`]'s lock
//! of its presenting side.
//!
//! DittoSR's frame generation is the same three calls on its runtime
//! ([`ffx::Library::Ditto`]), which makes a context of its own (no
//! swap chain) and answers its preparation and generation with its warp.
//! It takes FSR 3.1's preparation (`ffxDispatchDescFrameGenerationPrepare`),
//! not FSR 4's second one: the first's fields are the start of the second's,
//! so the same description is passed with the first's type, and the camera's
//! axes after them are not read.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::{ID3D12GraphicsCommandList, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_R16G16B16A16_FLOAT};
use windows::core::Interface;

use crate::ffx::{self, Header, OK, Resource};

/// `FfxApiCreateContextFramegenerationFlags`.
pub(crate) const ASYNC_WORKLOADS: u32 = 1 << 0;
const MOTION_VECTORS_AT_OUTPUT: u32 = 1 << 1;
const MOTION_VECTORS_JITTERED: u32 = 1 << 2;
const DEPTH_INVERTED: u32 = 1 << 3;
pub(crate) const HIGH_DYNAMIC_RANGE: u32 = 1 << 5;

/// `FFX_FRAMEGENERATION_FLAG_NO_SWAPCHAIN_CONTEXT_NOTIFY`.
const NO_SWAP_CHAIN: u32 = 1 << 3;

/// `FFX_FRAMEGENERATION_VERSION`: the headers these descriptions are from
/// (4.0.2).
const HEADERS_VERSION: u32 = (4 << 22) | 2;

/// `FfxApiBackbufferTransferFunction`.
const TRANSFER_SRGB: u32 = 0;
pub(crate) const TRANSFER_SCRGB: u32 = 2;

/// scRGB's 1.0 is 80 nits: a range of 0 to 80 leaves its values as they are
/// in the runtime's linear colour.
pub(crate) const SCRGB_LUMINANCE: [f32; 2] = [0.0, 80.0];

/// `FfxApiFrameGenerationDispatchFunc`: what the replacement swap chain calls
/// in its present to have a frame generated.
pub(crate) type GenerationCallback = unsafe extern "C" fn(*mut Generate, *mut c_void) -> u32;

/// `ffxCreateContextDescFrameGeneration`.
#[repr(C)]
struct CreateDesc {
    header: Header,
    flags: u32,
    display: [u32; 2],
    max_render: [u32; 2],
    format: u32,
}

/// `ffxCreateContextDescFrameGenerationVersion`.
#[repr(C)]
struct CreateVersion {
    header: Header,
    version: u32,
}

/// `ffxConfigureDescFrameGeneration`.
#[repr(C)]
pub(crate) struct Configure {
    header: Header,
    pub(crate) swap_chain: *mut c_void,
    present_callback: *const c_void,
    present_callback_context: *mut c_void,
    pub(crate) generation_callback: Option<GenerationCallback>,
    generation_callback_context: *mut c_void,
    pub(crate) enabled: bool,
    pub(crate) allow_async: bool,
    pub(crate) hudless: Resource,
    flags: u32,
    only_generated: bool,
    pub(crate) rect: [i32; 4],
    pub(crate) frame: u64,
}

/// What the replacement swap chain is told of a frame ([`crate::fsrsc`]).
pub(crate) struct ForSwapChain {
    /// The proxy AMD's swap chain context made.
    pub swap_chain: *mut c_void,
    pub enabled: bool,
    pub allow_async: bool,
    /// The colour without the interface, or [`Resource::NONE`].
    pub hudless: Resource,
    /// Left, top, width and height of the picture in the back buffer.
    pub rect: [i32; 4],
}

/// The configuration of frame number `frame` for the replacement swap chain:
/// its context is told (no [`NO_SWAP_CHAIN`]); off, it is left no callback.
pub(crate) fn for_swap_chain(frame: u64, callback: GenerationCallback, s: &ForSwapChain) -> Configure {
    Configure {
        header: Header::new(ffx::CONFIGURE_FRAMEGENERATION),
        swap_chain: s.swap_chain,
        present_callback: std::ptr::null(),
        present_callback_context: std::ptr::null_mut(),
        generation_callback: s.enabled.then_some(callback),
        generation_callback_context: std::ptr::null_mut(),
        enabled: s.enabled,
        allow_async: s.allow_async,
        hudless: if s.enabled { s.hudless } else { Resource::NONE },
        flags: 0,
        only_generated: false,
        rect: s.rect,
        frame,
    }
}

/// `ffxDispatchDescFrameGenerationPrepareV2`.
#[repr(C)]
struct Prepare {
    header: Header,
    frame: u64,
    flags: u32,
    list: *mut c_void,
    render: [u32; 2],
    jitter: [f32; 2],
    vectors_scale: [f32; 2],
    frame_ms: f32,
    reset: bool,
    near: f32,
    far: f32,
    fov: f32,
    meters: f32,
    depth: Resource,
    vectors: Resource,
    position: [f32; 3],
    up: [f32; 3],
    right: [f32; 3],
    forward: [f32; 3],
}

/// `ffxDispatchDescFrameGeneration`.
#[repr(C)]
pub(crate) struct Generate {
    pub(crate) header: Header,
    list: *mut c_void,
    picture: Resource,
    outputs: [Resource; 4],
    pub(crate) count: u32,
    pub(crate) reset: bool,
    pub(crate) transfer: u32,
    pub(crate) luminance: [f32; 2],
    rect: [i32; 4],
    frame: u64,
}

// The headers' layouts on x64 (`ffx_framegeneration.h`, `ffx_api_types.h`).
const _: () = {
    use std::mem::offset_of;
    assert!(offset_of!(Configure, generation_callback) == 40);
    assert!(offset_of!(Configure, enabled) == 56);
    assert!(offset_of!(Configure, allow_async) == 57);
    assert!(offset_of!(Configure, hudless) == 64);
    assert!(offset_of!(Configure, flags) == 112);
    assert!(offset_of!(Configure, only_generated) == 116);
    assert!(offset_of!(Configure, rect) == 120);
    assert!(offset_of!(Configure, frame) == 136);
    assert!(offset_of!(Generate, picture) == 24);
    assert!(offset_of!(Generate, outputs) == 72);
    assert!(offset_of!(Generate, count) == 264);
    assert!(offset_of!(Generate, reset) == 268);
    assert!(offset_of!(Generate, transfer) == 272);
    assert!(offset_of!(Generate, luminance) == 276);
    assert!(offset_of!(Generate, rect) == 284);
    assert!(offset_of!(Generate, frame) == 304);
    assert!(std::mem::size_of::<Resource>() == 48);
    assert!(std::mem::size_of::<CreateDesc>() == 40);
    assert!(std::mem::size_of::<Configure>() == 144);
    assert!(std::mem::size_of::<Prepare>() == 232);
    assert!(std::mem::size_of::<Generate>() == 312);
};

/// Err when the host device is removed: the frame generation runtime is then not called.
/// It makes objects of the device, which a removed device does not make, and called them
/// through the null it was given (an access violation reading 0 inside
/// `amd_fidelityfx_framegeneration_dx12.dll`, seen by other ports after the title's work
/// had removed the device): the crash report then named the runtime, not the removal.
pub(crate) fn refuse_removed() -> Result<(), String> {
    match crate::descriptor::host::device_removed() {
        Some(why) => Err(format!("the host device is removed ({why})")),
        None => Ok(()),
    }
}

/// The context's creation flags for these inputs and pictures; a context
/// is made again when they change.
pub(crate) fn flags(depth_inverted: bool, vectors_jittered: bool, vectors_at_output: bool, picture: DXGI_FORMAT) -> u32 {
    let mut flags = 0;
    for (on, flag) in [
        (depth_inverted, DEPTH_INVERTED),
        (vectors_jittered, MOTION_VECTORS_JITTERED),
        (vectors_at_output, MOTION_VECTORS_AT_OUTPUT),
        (hdr(picture), HIGH_DYNAMIC_RANGE),
    ] {
        if on {
            flags |= flag;
        }
    }
    flags
}

/// The swap chain's colour space is left at DXGI's default, which for a
/// half-float picture is linear scRGB: the one picture format of ours that
/// is high dynamic range.
pub(crate) fn hdr(picture: DXGI_FORMAT) -> bool {
    picture == DXGI_FORMAT_R16G16B16A16_FLOAT
}

/// A frame generation context of the runtime's.
pub(crate) struct Context {
    /// The runtime that made it.
    library: ffx::Library,
    handle: ffx::Context,
    /// The number of the next frame given to it.
    next: AtomicU64,
    /// The version the runtime runs for it, as it names it.
    pub(crate) provider: String,
    /// The card memory it took, in bytes (0: not said).
    pub(crate) memory: u64,
}

// SAFETY: the runtime's handle, used under [`crate::dlssfg`]'s lock.
unsafe impl Send for Context {}
// SAFETY: as above.
unsafe impl Sync for Context {}

impl Drop for Context {
    fn drop(&mut self) {
        let Some(api) = ffx::api(self.library) else { return };
        // Every list of ours that named the context has run (as for NGX's
        // feature, `crate::dlssfg`). The SDK's shutdown configures the
        // context off first to flush its replacement swap chain's work,
        // which there is none of here.
        // SAFETY: a context the runtime made.
        let result = unsafe { (api.destroy)(&mut self.handle, std::ptr::null()) };
        if result != OK {
            tracing::warn!(result, generator = self.library.name(), "frame generation: the context could not be destroyed");
        }
    }
}

/// What the preparation of a frame is given.
pub(crate) struct Inputs<'a> {
    /// Our copies of the frame's depth and motion vectors, in the state of
    /// a shader's read outside the pixel stage.
    pub depth: &'a ID3D12Resource,
    pub vectors: &'a ID3D12Resource,
    pub render: [u32; 2],
    /// As the title gives them to its upscaler: jitter in render pixels,
    /// the motion vectors' scale to pixels, the two plane distances in its
    /// order and the vertical field of view in radians.
    pub jitter: [f32; 2],
    pub vectors_scale: [f32; 2],
    pub planes: [f32; 2],
    pub fov: f32,
    pub frame_ms: f32,
    pub reset: bool,
    /// The camera in the world: its position and its unit axes.
    pub position: [f32; 3],
    pub up: [f32; 3],
    pub right: [f32; 3],
    pub forward: [f32; 3],
}

/// What one generation is given.
pub(crate) struct Frame<'a> {
    /// The swap chain the pictures are shown on.
    pub swap_chain: *mut c_void,
    pub inputs: Inputs<'a>,
    /// The title's picture, in the state of the inputs; and the generated
    /// one's texture, in the state of unordered access. Each is left as it was.
    pub picture: &'a ID3D12Resource,
    pub output: &'a ID3D12Resource,
    pub size: [u32; 2],
    pub format: DXGI_FORMAT,
    /// The colour without the interface (`crate::hudless`), read by the
    /// configuration; none: the input stays empty.
    pub hudless: Option<&'a ID3D12Resource>,
}

impl Context {
    /// The runtime that made it.
    pub(crate) fn library(&self) -> ffx::Library {
        self.library
    }

    /// A context for pictures of `size` and `format`, from inputs of
    /// `render` at most, with creation `flags` ([`flags`]).
    pub(crate) fn make(
        library: ffx::Library,
        size: [u32; 2],
        format: DXGI_FORMAT,
        render: [u32; 2],
        flags: u32,
    ) -> Result<Context, String> {
        let api = ffx::api(library).ok_or("no FidelityFX runtime")?;
        refuse_removed()?;
        let mut backend = ffx::backend().ok_or("no host device")?;
        let mut version =
            CreateVersion { header: Header { kind: ffx::CREATE_FRAMEGENERATION_VERSION, next: &mut backend.header }, version: HEADERS_VERSION };
        let mut desc = CreateDesc {
            header: Header { kind: ffx::CREATE_FRAMEGENERATION, next: &mut version.header },
            flags,
            display: size,
            max_render: render,
            format: ffx::surface_format(format),
        };
        let mut handle: ffx::Context = std::ptr::null_mut();
        // SAFETY: a chain of descriptions that live until the call returns;
        // no allocation callbacks.
        let result = unsafe { (api.create)(&mut handle, &mut desc.header, std::ptr::null()) };
        if result != OK || handle.is_null() {
            return Err(format!("the context could not be made (FidelityFX {result})"));
        }
        // (DittoSR's own context answers no version query.)
        let provider = ffx::provider(library, &mut handle).unwrap_or_else(|| match library {
            ffx::Library::Amd => "?".to_owned(),
            ffx::Library::Ditto => "DittoSR".to_owned(),
        });
        let memory = ffx::memory(library, &mut handle, ffx::QUERY_FRAMEGENERATION_GPU_MEMORY_USAGE);
        Ok(Context { library, handle, next: AtomicU64::new(0), provider, memory })
    }

    /// Records the generation of the frame before `f`'s picture on `list`;
    /// Err: the call that failed and its code.
    pub(crate) fn generate(&self, list: &ID3D12GraphicsCommandList, f: &Frame) -> Result<(), String> {
        let api = ffx::api(self.library).ok_or("no FidelityFX runtime")?;
        refuse_removed()?;
        let frame = self.next.fetch_add(1, Relaxed);
        let rect = [0, 0, f.size[0] as i32, f.size[1] as i32];
        let mut handle = self.handle;
        let configure = Configure {
            header: Header::new(ffx::CONFIGURE_FRAMEGENERATION),
            swap_chain: f.swap_chain,
            present_callback: std::ptr::null(),
            present_callback_context: std::ptr::null_mut(),
            generation_callback: None,
            generation_callback_context: std::ptr::null_mut(),
            enabled: true,
            allow_async: false,
            hudless: f.hudless.map_or(Resource::NONE, |t| ffx::resource(t, ffx::STATE_COMPUTE_READ)),
            flags: NO_SWAP_CHAIN,
            only_generated: false,
            rect,
            frame,
        };
        // SAFETY: a context the runtime made and a description that lives
        // until the call returns.
        let result = unsafe { (api.configure)(&mut handle, &configure.header) };
        if result != OK {
            return Err(format!("configuring returned FidelityFX {result}"));
        }
        self.prepare(list, frame, NO_SWAP_CHAIN, &f.inputs)?;
        let mut outputs = [Resource::NONE; 4];
        outputs[0] = ffx::resource(f.output, ffx::STATE_UNORDERED_ACCESS);
        let hdr = hdr(f.format);
        let generate = Generate {
            header: Header::new(ffx::DISPATCH_FRAMEGENERATION),
            list: list.as_raw(),
            picture: ffx::resource(f.picture, ffx::STATE_COMPUTE_READ),
            outputs,
            count: 1,
            reset: f.inputs.reset,
            transfer: if hdr { TRANSFER_SCRGB } else { TRANSFER_SRGB },
            luminance: if hdr { SCRGB_LUMINANCE } else { [0.0, 0.0] },
            rect,
            frame,
        };
        // SAFETY: as above.
        let result = unsafe { (api.dispatch)(&mut handle, &generate.header) };
        if result != OK {
            return Err(format!("the generation returned FidelityFX {result}"));
        }
        Ok(())
    }

    /// Records the preparation of frame number `frame` on `list`.
    fn prepare(&self, list: &ID3D12GraphicsCommandList, frame: u64, flags: u32, i: &Inputs) -> Result<(), String> {
        let api = ffx::api(self.library).ok_or("no FidelityFX runtime")?;
        let prepare = Prepare {
            header: Header::new(match self.library {
                ffx::Library::Amd => ffx::DISPATCH_FRAMEGENERATION_PREPARE_V2,
                // The first preparation's fields: the start of this one
                // (module comment).
                ffx::Library::Ditto => ffx::DISPATCH_FRAMEGENERATION_PREPARE,
            }),
            frame,
            flags,
            list: list.as_raw(),
            render: i.render,
            jitter: i.jitter,
            vectors_scale: i.vectors_scale.map(|v| if v == 0.0 { 1.0 } else { v }),
            frame_ms: i.frame_ms,
            reset: i.reset,
            near: i.planes[0],
            far: i.planes[1],
            fov: i.fov,
            // As AMD's sample: the runtime's own unit.
            meters: 0.0,
            depth: ffx::resource(i.depth, ffx::STATE_COMPUTE_READ),
            vectors: ffx::resource(i.vectors, ffx::STATE_COMPUTE_READ),
            position: i.position,
            up: i.up,
            right: i.right,
            forward: i.forward,
        };
        let mut handle = self.handle;
        // SAFETY: a context the runtime made, a description that lives until
        // the call returns, an open list of ours and live textures.
        let result = unsafe { (api.dispatch)(&mut handle, &prepare.header) };
        if result != OK {
            return Err(format!("the preparation returned FidelityFX {result}"));
        }
        Ok(())
    }

    /// The runtime's handle, for the generation the replacement swap chain
    /// asks for in its present ([`crate::fsrsc`]).
    pub(crate) fn handle(&self) -> ffx::Context {
        self.handle
    }

    /// Tells the replacement swap chain and this context of the next frame;
    /// its number, one more than the last frame's. Off, the runtime waits for
    /// its presents and ends its threads before it returns.
    pub(crate) fn configure_swap_chain(&self, callback: GenerationCallback, s: &ForSwapChain) -> Result<u64, String> {
        let api = ffx::api(self.library).ok_or("no FidelityFX runtime")?;
        if s.enabled {
            refuse_removed()?;
        }
        let frame = self.next.fetch_add(1, Relaxed);
        let configure = for_swap_chain(frame, callback, s);
        let mut handle = self.handle;
        // SAFETY: a context the runtime made and a description that lives
        // until the call returns; the swap chain's proxy is alive.
        let result = unsafe { (api.configure)(&mut handle, &configure.header) };
        if result != OK {
            return Err(format!("configuring returned FidelityFX {result}"));
        }
        Ok(frame)
    }

    /// Records the preparation of frame number `frame`, configured by
    /// [`Context::configure_swap_chain`], on `list`.
    pub(crate) fn prepare_for_swap_chain(&self, list: &ID3D12GraphicsCommandList, frame: u64, i: &Inputs) -> Result<(), String> {
        refuse_removed()?;
        self.prepare(list, frame, 0, i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn never(_: *mut Generate, _: *mut c_void) -> u32 {
        OK
    }

    fn told(enabled: bool) -> Configure {
        let hudless = Resource { resource: 0x20 as *mut c_void, state: ffx::STATE_COPY_DEST, ..Resource::NONE };
        for_swap_chain(
            7,
            never,
            &ForSwapChain { swap_chain: 0x10 as *mut c_void, enabled, allow_async: true, hudless, rect: [0, 72, 2560, 1296] },
        )
    }

    #[test]
    fn the_swap_chain_is_told_of_a_frame_with_its_number_and_rect() {
        let c = told(true);
        assert_eq!(c.header.kind, 0x0002_0002);
        assert_eq!((c.frame, c.rect), (7, [0, 72, 2560, 1296]));
        assert_eq!(c.swap_chain as usize, 0x10);
        assert!(c.enabled && c.allow_async && c.generation_callback.is_some());
        assert_eq!((c.hudless.resource as usize, c.hudless.state), (0x20, 1 << 5));
        // Its context is told, and it puts the interface on itself.
        assert_eq!(c.flags & NO_SWAP_CHAIN, 0);
        assert!(c.present_callback.is_null() && !c.only_generated);
    }

    /// Off: no callback is left to it, nor a texture we may release.
    #[test]
    fn the_swap_chain_turned_off_keeps_nothing_of_ours() {
        let c = told(false);
        assert!(!c.enabled && c.generation_callback.is_none());
        assert!(c.hudless.resource.is_null());
    }
}
