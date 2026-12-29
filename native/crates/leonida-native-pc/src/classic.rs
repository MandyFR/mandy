//! What of the usual engine (`crates/leonida-gpu`) this one has as it stands there: `build.rs` takes the files, which are the one place to change it.
//!
//! * `color`, `finish`: the player's filters of the finished picture, their settings and what their program is given ([`crate::render::screen`] draws
//!   with it).
//! * `frame`: what shows frames at even intervals that come slower than the limit ([`crate::render::pace`] waits by it).
//! * `mvfg`: that engine's own frame generation, which needs no library and runs on any card ([`crate::render::screen`]).
//! * `advisor`: what is said on the picture when something slows the game down for long ([`crate::render::advisor`]).
//! * `firefly`: the rule and the program that take points that flash out of a picture ([`crate::render::sparkles`]).
//! * `dlssnr`: NVIDIA's neural rendering over DLSS's picture ([`crate::render::neural`]).
//! * `tape`: calls noted one behind the other, for another thread to make ([`crate::render`], `noted.rs`).
//! * `wakes`: the recording threads are woken once a frame's jobs are all queued ([`crate::engine::order`]).
//! * `xefg`: Intel's frame generation, which is a window's buffers of its own ([`crate::render::screen`]).
//! * `mfg`: more than 2x of DLSS's frame generation on an RTX 40, and whether the player's own MFG Unlocker is in ([`crate::render::unlocker`]).
//! * `by_mode`: the model DLSS works with where none is chosen, by the quality and the card ([`crate::render::dlss`]).
//! * `xess`: Intel's upscaler, as far as its library is concerned ([`crate::render::xess`]).
//!
//! The rest of this file is what they ask of the rest of that engine.
#![allow(clippy::all, dead_code, unused_imports, private_interfaces, unexpected_cfgs, reason = "another crate's source")]

include!(concat!(env!("OUT_DIR"), "/classic/modules.rs"));

/// The folder that has `file`, or has it in its `folder`: that of `leonida.exe` (which says where it is by `LEONIDA_NATIVE_BESIDE`), this program's, or
/// the one above.
pub fn folder_with(folder: &str, file: &str) -> Option<std::path::PathBuf> {
    let beside = std::env::var_os("LEONIDA_NATIVE_BESIDE").filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
    let own = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let above = own.parent().map(std::path::Path::to_path_buf);
    let has = |at: &std::path::PathBuf| at.join(folder).join(file).is_file() || at.join(file).is_file();
    [beside, Some(own.clone()), above].into_iter().flatten().find(has).or(Some(own))
}

/// How [`wakes`] stands among this engine's own changes of the recording.
pub(crate) mod recording {
    pub(crate) use crate::engine::order::wakes_late;
    pub(crate) use crate::engine::phases::waits_through;
}

pub mod hdr {
    /// The window's colours are those of a screen in HDR.
    pub fn hdr_active() -> bool {
        crate::render::hdr::on()
    }
}

/// What is known of generated pictures.
pub mod dlssfg {
    use std::sync::Arc;

    use windows::Win32::Graphics::Direct3D12::*;

    use crate::render::generate;

    pub(crate) const DLSSG_FILE: &str = "nvngx_dlssg.dll";

    pub fn armed() -> bool {
        generate::makes()
    }

    /// Who is to make them, by the usual engine's numbers, and how many to a frame.
    pub fn asked_generator() -> u32 {
        if generate::asks_intel() { super::xefg::GENERATOR } else { 0 }
    }

    pub fn asked_count() -> u32 {
        generate::asked()
    }

    /// Where ours of a frame's depth and movements lie between lists.
    pub const XEFG_INPUT_STATE: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_COMMON;

    pub struct XefgInputs {
        pub depth: ID3D12Resource,
        pub vectors: ID3D12Resource,
        pub vectors_size: [u32; 2],
        pub vectors_scale: [f32; 2],
        pub jitter: [f32; 2],
        pub reset: bool,
        pub depth_inverted: bool,
        pub vectors_jittered: bool,
        pub vectors_at_output: bool,
        pub camera: Option<([[f32; 4]; 4], [[f32; 4]; 4])>,
        pub keep: Arc<dyn std::any::Any + Send + Sync>,
    }

    pub fn take_for_xefg() -> Option<XefgInputs> {
        generate::for_xefg()
    }

    pub fn streamline_count() -> u32 {
        0
    }
}

pub mod slfg {
    /// Whether Windows finds the file signed by somebody it trusts. (An error: `TRUST_E_NOSIGNATURE`, whatever it is.)
    pub fn authenticode(file: &std::path::Path) -> Result<(), u32> {
        if crate::render::is_signed(file) { Ok(()) } else { Err(0x800B_0100) }
    }
}

pub mod object {
    pub type This = *mut core::ffi::c_void;
}

/// Marks of the title's upscaler (`ffx_upscale.h`), and two descriptions nobody reads here.
pub mod fsr {
    pub const DISPLAY_RESOLUTION_MV: u32 = 1 << 1;
    pub const MV_JITTERED: u32 = 1 << 2;
    pub const DEPTH_INVERTED: u32 = 1 << 3;
    pub struct Described;
    pub struct DispatchUpscale;
}

pub mod host {
    use std::sync::OnceLock;

    use windows::Win32::Graphics::Direct3D12::*;

    /// An open list, and what it was made of if it is one of [`Host::new_list`].
    pub struct HostList {
        pub list: ID3D12GraphicsCommandList,
        own: Option<ID3D12CommandAllocator>,
    }

    impl HostList {
        pub fn of(list: ID3D12GraphicsCommandList) -> HostList {
            HostList { list, own: None }
        }

        /// It stays until the card is long through with the list.
        pub fn hold(&self, what: Box<dyn std::any::Any + Send>) {
            crate::render::neural::hold(what);
        }

        pub fn close(&self) {
            // SAFETY: an open list of ours. (An error shows where it is run.)
            let _ = unsafe { self.list.Close() };
        }
    }

    pub struct Host {
        pub device: ID3D12Device,
    }

    impl Host {
        pub fn adapter_memory(&self) -> u64 {
            crate::render::card_memory()
        }

        pub fn is_nvidia_blackwell(&self) -> bool {
            crate::render::neural::made_for_it()
        }

        pub fn adapter_vendor_id(&self) -> Option<u32> {
            crate::render::figures::card_ids().map(|(vendor, ..)| vendor)
        }

        pub fn adapter_name(&self) -> Option<(String, u32)> {
            crate::render::card_name().map(|name| (name, 0))
        }

        /// (Only asked for what is not here.)
        pub fn nvidia_driver_version(&self) -> Option<u32> {
            None
        }

        /// What there is room for and what is used: of the card's memory, and of the PC's.
        pub fn video_memory_groups(&self) -> Option<[[u64; 2]; 2]> {
            crate::render::figures::memory().map(|both| both.map(|[used, room]| [room, used]))
        }

        pub fn video_memory(&self) -> Option<[u64; 4]> {
            self.video_memory_groups().map(|[[a, b], [c, d]]| [a, b, c, d])
        }

        pub fn new_list(&self) -> windows::core::Result<HostList> {
            // SAFETY: plain creations.
            unsafe {
                let own: ID3D12CommandAllocator = self.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                let list: ID3D12GraphicsCommandList = self.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &own, None)?;
                crate::render::ours::recording(&own, &list);
                Ok(HostList { list, own: Some(own) })
            }
        }

        /// Runs them and waits for that.
        pub fn execute(&self, lists: &[&HostList]) {
            use windows::core::Interface;
            // SAFETY: closed lists of ours, on a queue that goes when they have run.
            let done = (|| unsafe {
                let queue = crate::render::queues::Queue::of_kind(&self.device, D3D12_COMMAND_LIST_TYPE_DIRECT)?;
                let all = lists.iter().map(|l| l.list.cast().map(Some)).collect::<windows::core::Result<Vec<_>>>()?;
                queue.ExecuteCommandLists(&all);
                let fence: ID3D12Fence = self.device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
                queue.Signal(&fence, 1)?;
                fence.SetEventOnCompletion(1, Default::default())
            })();
            if let Err(e) = done {
                tracing::warn!("a list of ours did not run: {e}");
            }
        }
    }

    /// What the card may still use, for as long as it may.
    pub fn retire<T: Send + 'static>(what: T) {
        crate::render::neural::hold(Box::new(what));
    }

    pub fn on_wine() -> bool {
        crate::panels::on_wine()
    }

    static HOST: OnceLock<Host> = OnceLock::new();

    /// The card that everything here draws with. (The first one stays.)
    pub fn is(device: &ID3D12Device) {
        HOST.get_or_init(|| Host { device: device.clone() });
    }

    pub fn host() -> Option<&'static Host> {
        HOST.get()
    }

    pub fn host_if_initialized() -> Option<&'static Host> {
        HOST.get()
    }

    pub fn root_param_constants(shader_register: u32, count: u32) -> D3D12_ROOT_PARAMETER {
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: shader_register, RegisterSpace: 0, Num32BitValues: count } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        }
    }

    pub fn transition(resource: &ID3D12Resource, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
        D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    // SAFETY: a borrowed pointer; the barrier never releases it.
                    pResource: unsafe { std::mem::transmute_copy(resource) },
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: before,
                    StateAfter: after,
                }),
            },
        }
    }

    /// Windows' own compiler for programs of the card's.
    pub fn compile(source: &str, entry: windows::core::PCSTR, target: windows::core::PCSTR) -> windows::core::Result<Vec<u8>> {
        use windows::Win32::Graphics::Direct3D::{Fxc::D3DCompile, ID3DBlob};
        // SAFETY: a blob's own bytes, copied before it goes.
        let bytes = |blob: &ID3DBlob| unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()) }.to_vec();
        let (mut code, mut errors) = (None::<ID3DBlob>, None::<ID3DBlob>);
        // SAFETY: the source and the names live through the call; places for the answers.
        let done = unsafe { D3DCompile(source.as_ptr().cast(), source.len(), windows::core::s!("mandy"), None, None, entry, target, 0, 0, &mut code, Some(&mut errors)) };
        if let (Err(_), Some(errors)) = (&done, &errors) {
            tracing::warn!("a program of ours for the card does not compile: {}", String::from_utf8_lossy(&bytes(errors)));
        }
        done?;
        Ok(bytes(&code.ok_or_else(windows::core::Error::empty)?))
    }
}

/// (That engine's account of its memory. This one has none for these.)
pub mod hostmem {
    use windows::Win32::Graphics::Direct3D12::*;

    pub enum Pool {
        FrameGen,
        Sharpen,
    }

    pub fn committed(_: Pool, _: &D3D12_HEAP_PROPERTIES, _: &ID3D12Resource) {}
}

pub mod residency {
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::core::Interface;

    pub enum Priority {
        Critical,
    }

    /// On a full card Windows puts it away last.
    pub fn set_resource(device: &ID3D12Device, resource: &ID3D12Resource, _: Priority) {
        if let (Ok(device), Ok(it)) = (device.cast::<ID3D12Device1>(), resource.cast::<ID3D12Pageable>()) {
            // SAFETY: a live texture of this device's, and as many priorities.
            let _ = unsafe { device.SetResidencyPriority(1, &Some(it), &D3D12_RESIDENCY_PRIORITY_MAXIMUM) };
        }
    }
}

/// NGX, the driver's part for NVIDIA's libraries, as `dlssnr` asks for it.
pub mod dlss {
    use core::ffi::CStr;

    pub(crate) use crate::render::dlss::{Create, Destroy as DestroyParams, Evaluate, GetParams, Params, Release as ReleaseFeature, well as succeeded};
    use crate::render::dlss::{self, Map as Ours};

    /// The number of DLSS among the upscalers, and of the one that makes the pictures (0: another one).
    pub const DLSS: u32 = 1;

    pub fn upscaler() -> u32 {
        u32::from(dlss::makes())
    }

    /// (The library's parameters are laid out in one way here.)
    #[derive(Clone, Copy)]
    pub struct Layout;

    #[derive(Clone, Copy)]
    pub struct Ngx {
        pub allocate: GetParams,
        pub capability: GetParams,
        pub destroy: DestroyParams,
        pub create: Create,
        pub evaluate: Evaluate,
        pub release: ReleaseFeature,
        pub layout: Layout,
    }

    pub struct Map {
        pub params: *mut Params,
        pub layout: Layout,
    }

    impl Map {
        pub fn set_u32(&self, name: &CStr, value: u32) {
            Ours(self.params).u32(name, value);
        }

        pub fn set_i32(&self, name: &CStr, value: i32) {
            Ours(self.params).i32(name, value);
        }

        pub fn set_f32(&self, name: &CStr, value: f32) {
            Ours(self.params).f32(name, value);
        }

        pub fn set_resource(&self, name: &CStr, value: *mut core::ffi::c_void) {
            Ours(self.params).resource(name, value);
        }
    }

    pub fn lock() -> std::sync::MutexGuard<'static, ()> {
        dlss::held(&dlss::ONE)
    }

    pub fn result_text(said: u32) -> String {
        format!("{said:#x}")
    }

    pub fn model_folder() -> Option<String> {
        crate::render::neural::folder()
    }
}

/// A library for the older cards that NVIDIA did not sign, and what makes it run: none of that is here.
pub mod neural {
    pub mod caller {
        pub fn scoped<T>(call: impl FnOnce() -> T) -> T {
            call()
        }
    }

    pub mod direct {
        use std::sync::Arc;

        use super::super::dlss::{Create, Evaluate, Ngx, ReleaseFeature};

        pub const MIN_DRIVER: u32 = u32::MAX;
        pub const OUT_OF_DATE: u32 = 0;
        pub const UPDATE: &str = "";

        #[derive(Clone, Copy)]
        pub struct Calls {
            pub create: Create,
            pub evaluate: Evaluate,
            pub release: ReleaseFeature,
        }

        pub struct Session {
            pub calls: Calls,
        }

        pub fn present() -> bool {
            false
        }

        pub fn compat(_: &[std::path::PathBuf]) -> Result<(), String> {
            Err("it is not here".into())
        }

        pub fn session(_: (), _: &windows::Win32::Graphics::Direct3D12::ID3D12Device, _: &Ngx) -> Result<Arc<Session>, String> {
            Err("it is not here".into())
        }
    }
}

pub mod draw {
    /// (The list goes on for nobody after ours.)
    pub struct State;

    impl State {
        pub fn after_foreign(&mut self, _: &super::host::HostList) {}
    }
}

pub mod cardmem {
    /// What there is room for on the card, and what is used.
    #[derive(Clone, Copy)]
    pub struct Figures {
        pub budget: u64,
        pub used: u64,
    }

    impl Figures {
        pub fn target(&self) -> u64 {
            self.budget.saturating_sub((self.budget / 16).max(256 << 20))
        }

        pub fn before_margin(&self) -> Figures {
            *self
        }

        pub fn over_budget(&self) -> bool {
            self.used > self.budget
        }
    }

    pub fn figures() -> Option<Figures> {
        crate::render::card_memory_used().map(|[used, budget]| Figures { budget, used })
    }
}

pub mod cardzones {
    pub fn own(_: &super::host::HostList, _: &str) {}
}

pub mod shows {
    use windows::Win32::Graphics::Direct3D12::*;

    pub fn wrote(_: D3D12_CPU_DESCRIPTOR_HANDLE, _: Option<&ID3D12Resource>, _: &str) {}
}
