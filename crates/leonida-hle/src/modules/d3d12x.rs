//! `d3d12_xs.dll`: virtual memory setup, device creation, root signature
//! serialization. The device and everything it creates live in
//! `leonida-gpu`.

use std::ffi::c_void;

use leonida_gpu::device;
use leonida_gpu::object::{HRESULT, Iid, Object};

use crate::{HleExport, HleModule};

/// Device creation; first hands the device the title's general allocator
/// (`XMemAlloc`, which honours the title's hooks) for resource memory.
extern "system" fn create_device(
    adapter: *const c_void,
    parameters: *const u32,
    iid: *const Iid,
    out: *mut *const Object,
) -> HRESULT {
    leonida_gpu::resource::use_allocator(super::xmem::XMemAlloc, super::xmem::XMemFree);
    leonida_gpu::on_failure(host_gpu_failed);
    leonida_gpu::ending::prepare(host_gpu_failing);
    leonida_loader::card_wait_from(leonida_gpu::card_wait);
    leonida_gpu::refusal::title_runs();
    device::create(adapter, parameters, iid, out)
}

/// The cause of a host GPU failure, noted before its report is gathered, which can stand in the driver.
fn host_gpu_failing(what: &str) {
    leonida_loader::last_steps::said(format_args!("{}: {what}", leonida_core::runinfo::CARD_FAILED));
    leonida_loader::log_note(&format!("leonida: the card failed, the report follows: {what}"));
}

/// A host GPU failure ends the run like a crash: reported to the crash log,
/// then the process ends as the console ends a title.
fn host_gpu_failed(what: &str) -> ! {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    super::gameinput::shutdown();
    super::xgamesave::settle();
    leonida_loader::log_crash(&format!("leonida: host GPU failure: {what}"));
    // The pipelines noted in the last seconds, for the next run (Mandy's).
    leonida_gpu::pipeline::known::flush_on_gpu_failure();
    // What Windows' own log says of the card is written, and read by a thread of its own, a moment after the loss.
    leonida_gpu::outside::windows_log_said(std::time::Duration::from_millis(3000));
    const DXGI_ERROR_DEVICE_REMOVED: u32 = 0x887A_0005;
    // SAFETY: ends our own process.
    unsafe { TerminateProcess(GetCurrentProcess(), DXGI_ERROR_DEVICE_REMOVED) };
    unreachable!("the process has ended")
}

/// Keeps the host's translations of the title's shaders in `dir` (a
/// folder of the cache) across runs, and its compiled pipelines in
/// `pipelines` (beside it, `<cache>/pipelines`, unless the user names
/// another folder: `LEONIDA_PIPELINE_CACHE_DIR`).
pub fn use_shader_cache(dir: std::path::PathBuf, pipelines: std::path::PathBuf) {
    leonida_gpu::pipeline::use_pipeline_cache(pipelines);
    leonida_gpu::shader_cache::use_shader_cache(dir);
}

/// Translates `container` into the cache ([`use_shader_cache`]) ahead of
/// any run: whether it was there already, or why it does not translate.
pub fn precompile(container: &[u8]) -> Result<bool, String> {
    #[cfg(windows)]
    {
        leonida_gpu::shader_cache::precompile(container)
    }
    #[cfg(not(windows))]
    {
        let _ = container;
        Err("no host".into())
    }
}

pub use leonida_gpu::pipeline::{
    configure_graphics_pipeline_residency, ingame_tick, notices_from, render_phases_built, render_phases_hooked,
    save_pipeline_cache, stacks_at_stall,
};
/// Our own compiled shaders in place of translations, for the run's start and the offline
/// translator.
pub use leonida_gpu::shader_replace;

/// Caps implicit swapchain sizing (used when no explicit resolution was requested)
/// so a high-res UI overlay plane does not inflate a default Series S swapchain to 4K.
pub fn set_default_present_cap(width: u32, height: u32) {
    leonida_gpu::set_default_present_cap(width, height);
}

/// The title's watchdog heartbeat is at `at`: it is fed while the title's
/// threads wait for pipelines.
pub fn feed_watchdog_at(at: usize) {
    leonida_gpu::pipeline::feed_watchdog_at(at);
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "d3d12x",
        dlls: &["d3d12_xs.dll"],
        exports: vec![
            HleExport {
                name: "D3D12ConfigureVirtualMemoryX",
                address: device::configure_virtual_memory as *const () as usize,
            },
            HleExport {
                name: "D3D12XboxCreateDevice",
                address: create_device as *const () as usize,
            },
            HleExport {
                name: "D3D12SerializeRootSignature",
                address: leonida_gpu::root::serialize as *const () as usize,
            },
            HleExport {
                name: "D3D12SerializeVersionedRootSignature",
                address: leonida_gpu::root::serialize_versioned as *const () as usize,
            },
            // The AMD upscaler's (Series S).
            HleExport {
                name: "D3D12CreateRootSignatureDeserializer",
                address: leonida_gpu::root::create_deserializer as *const () as usize,
            },
            // A data import: the title reads the id at this address.
            HleExport {
                name: "IID_ID3D12Device",
                address: (&raw const device::IID) as usize,
            },
        ],
    }
}

/// Computes the experimental title-side HUD dimensions selected in settings.
pub use leonida_gpu::hud_layout::{
    enable_live, selected_edges, selected_virtual_size, set_active_virtual_size, virtual_hud,
};
