//! The creation of the title's pipelines on an AMD card, where the driver's
//! shader compiler (`amdxc64.dll`) can read near address 0 and end the game:
//! that read fails the one creation instead, and the draws with that
//! pipeline are left out as for any the driver refuses.
//! `LEONIDA_COMPILER_GUARD=0`: as without it. Only a native AMD card; every
//! other card calls the driver as before. Not tried on an AMD card yet.
//!
//! The interrupted compiler may keep a lock: the pipeline is not asked again
//! in other forms ([`faulted`]), and the processes that only make pipelines
//! run without the guard (`apps/leonida` `warm.rs`): there a fault ends the
//! process, which names its pipeline and starts with a driver afresh.
//! Adapted from skuza-oss/vodka, GPL-3.0-or-later (see docs/credits.md).

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMPUTE_PIPELINE_STATE_DESC, D3D12_GRAPHICS_PIPELINE_STATE_DESC, D3D12_PIPELINE_STATE_STREAM_DESC,
    ID3D12Device, ID3D12Device2, ID3D12PipelineState,
};
use windows::core::{GUID, HRESULT, Interface, Result};

/// What the C half says of a fault it caught (all 0: none).
#[repr(C)]
#[derive(Default)]
struct Fault {
    instruction: usize,
    module_base: usize,
    read_address: usize,
}

/// What a creation whose fault was caught fails with (a code of ours, the
/// customer bit set: no driver gives it).
const FAULTED: HRESULT = HRESULT(0xA04C_0001_u32 as i32);

/// Whether a creation failed with `code` because the compiler faulted: it is
/// not tried again without its blob or its geometry stage.
pub(super) fn faulted(code: HRESULT) -> bool {
    code == FAULTED
}

type Guarded<D> = unsafe extern "C" fn(*mut c_void, *const D, *const GUID, *mut *mut c_void, *mut Fault) -> HRESULT;

unsafe extern "C" {
    fn leonida_guarded_compute(
        device: *mut c_void,
        desc: *const D3D12_COMPUTE_PIPELINE_STATE_DESC,
        iid: *const GUID,
        out: *mut *mut c_void,
        fault: *mut Fault,
    ) -> HRESULT;
    fn leonida_guarded_graphics(
        device: *mut c_void,
        desc: *const D3D12_GRAPHICS_PIPELINE_STATE_DESC,
        iid: *const GUID,
        out: *mut *mut c_void,
        fault: *mut Fault,
    ) -> HRESULT;
    fn leonida_guarded_stream(
        device: *mut c_void,
        desc: *const D3D12_PIPELINE_STATE_STREAM_DESC,
        iid: *const GUID,
        out: *mut *mut c_void,
        fault: *mut Fault,
    ) -> HRESULT;
}

/// The rule of [`on`]: `off` is `LEONIDA_COMPILER_GUARD` saying so.
fn guards(amd: bool, wine: bool, off: bool) -> bool {
    amd && !wine && !off
}

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    let Some(host) = crate::host::host_if_initialized() else { return false };
    *ON.get_or_init(|| {
        let name = "LEONIDA_COMPILER_GUARD";
        let off = std::env::var_os(name).is_some_and(|v| !v.is_empty() && !leonida_core::switch::value_on(name, Some(&v)));
        let on = guards(host.is_amd(), crate::host::on_wine(), off);
        if on {
            tracing::info!("host pipelines: a fault of the AMD driver's shader compiler fails its pipeline, not the game (LEONIDA_COMPILER_GUARD=0: off)");
        }
        on
    })
}

/// As `ID3D12Device::CreateComputePipelineState`.
///
/// # Safety
/// As that call: `desc` and what it points at live through it.
pub(crate) unsafe fn compute(device: &ID3D12Device, desc: &D3D12_COMPUTE_PIPELINE_STATE_DESC) -> Result<ID3D12PipelineState> {
    if on() {
        // SAFETY: the caller's; the interface is the function's.
        return unsafe { guarded(leonida_guarded_compute, device.as_raw(), desc) };
    }
    // SAFETY: the caller's.
    unsafe { device.CreateComputePipelineState(desc) }
}

/// As `ID3D12Device::CreateGraphicsPipelineState`.
///
/// # Safety
/// As that call: `desc` and what it points at live through it.
pub(crate) unsafe fn graphics(device: &ID3D12Device, desc: &D3D12_GRAPHICS_PIPELINE_STATE_DESC) -> Result<ID3D12PipelineState> {
    if on() {
        // SAFETY: the caller's; the interface is the function's.
        return unsafe { guarded(leonida_guarded_graphics, device.as_raw(), desc) };
    }
    // SAFETY: the caller's.
    unsafe { device.CreateGraphicsPipelineState(desc) }
}

/// As `ID3D12Device2::CreatePipelineState`.
///
/// # Safety
/// As that call: `desc` and what it points at live through it.
pub(crate) unsafe fn stream(device: &ID3D12Device2, desc: &D3D12_PIPELINE_STATE_STREAM_DESC) -> Result<ID3D12PipelineState> {
    if on() {
        // SAFETY: the caller's; the interface is the function's.
        return unsafe { guarded(leonida_guarded_stream, device.as_raw(), desc) };
    }
    // SAFETY: the caller's.
    unsafe { device.CreatePipelineState(desc) }
}

/// # Safety
/// `device` is the interface `create` takes; `desc` as the creation asks.
unsafe fn guarded<D>(create: Guarded<D>, device: *mut c_void, desc: &D) -> Result<ID3D12PipelineState> {
    let mut fault = Fault::default();
    let mut out = std::ptr::null_mut();
    // SAFETY: the caller's; one call, which never comes back into Rust.
    let code = unsafe { create(device, desc, &ID3D12PipelineState::IID, &mut out, &mut fault) };
    if fault.module_base != 0 {
        tracing::error!(
            at = format_args!("amdxc64.dll+{:#x}", fault.instruction - fault.module_base),
            read = format_args!("{:#x}", fault.read_address),
            "host pipeline: the AMD driver's shader compiler faulted; this pipeline is left out, the game goes on (LEONIDA_COMPILER_GUARD)"
        );
        return Err(FAULTED.into());
    }
    code.ok()?;
    if out.is_null() {
        return Err(windows::Win32::Foundation::E_POINTER.into());
    }
    // SAFETY: a creation that succeeded gave a pipeline of this interface, with the reference it hands over.
    Ok(unsafe { ID3D12PipelineState::from_raw(out) })
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, HMODULE};
    use windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_RECORD;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

    use super::{Fault, guards};

    #[test]
    fn only_a_native_amd_card_is_guarded_and_the_switch_turns_it_off() {
        assert!(guards(true, false, false));
        assert!(!guards(true, false, true));
        assert!(!guards(true, true, false));
        assert!(!guards(false, false, false));
    }

    /// A real fault under the guard: a device whose creation reads address 8,
    /// this program standing in for the compiler's module.
    #[test]
    fn a_fault_in_the_creation_comes_back_as_a_failure() {
        use windows::Win32::Graphics::Direct3D12::{D3D12_COMPUTE_PIPELINE_STATE_DESC, ID3D12PipelineState};
        use windows::core::Interface;
        unsafe extern "C" {
            fn leonida_guarded_compute_for(
                module: HMODULE,
                device: *mut std::ffi::c_void,
                desc: *const D3D12_COMPUTE_PIPELINE_STATE_DESC,
                iid: *const windows::core::GUID,
                out: *mut *mut std::ffi::c_void,
                fault: *mut Fault,
            ) -> windows::core::HRESULT;
            fn leonida_faulting_device() -> *mut std::ffi::c_void;
        }
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC::default();
        let mut out = std::ptr::dangling_mut();
        let mut fault = Fault::default();
        // SAFETY: the stand-in device's creation only faults; the rest is live.
        let code = unsafe {
            let this = GetModuleHandleW(std::ptr::null());
            leonida_guarded_compute_for(this, leonida_faulting_device(), &desc, &ID3D12PipelineState::IID, &mut out, &mut fault)
        };
        assert!(code.is_err() && out.is_null());
        assert_eq!(fault.read_address, 8);
        assert_ne!(fault.module_base, 0);
    }

    /// Made-up records, with this program as the compiler's module: no fault
    /// is raised and no driver is needed.
    #[test]
    fn only_a_read_near_zero_by_the_compiler_is_caught() {
        unsafe extern "C" {
            fn leonida_compiler_filter(record: *const EXCEPTION_RECORD, compiler: HMODULE, fault: *mut Fault) -> i32;
        }
        // SAFETY: the module of this program, always loaded.
        let this = unsafe { GetModuleHandleW(std::ptr::null()) };
        // SAFETY: as above.
        let other = unsafe { GetModuleHandleW(windows::core::w!("ntdll.dll").as_ptr()) };
        assert!(!this.is_null() && !other.is_null() && this != other);
        let caught = |record: &EXCEPTION_RECORD, module| {
            let mut fault = Fault::default();
            // SAFETY: a live record, which the filter only reads.
            let taken = unsafe { leonida_compiler_filter(record, module, &mut fault) } == 1;
            assert_eq!(taken, fault.module_base != 0);
            taken
        };
        let read_at = |address: usize| {
            // SAFETY: integers and pointers only.
            let mut r: EXCEPTION_RECORD = unsafe { std::mem::zeroed() };
            r.ExceptionCode = EXCEPTION_ACCESS_VIOLATION;
            r.ExceptionAddress = this.cast();
            r.NumberParameters = 2;
            r.ExceptionInformation[1] = address;
            r
        };
        assert!(caught(&read_at(8), this));
        assert!(caught(&read_at(0xffff), this));
        assert!(!caught(&read_at(0x10000), this), "a read elsewhere");
        assert!(!caught(&read_at(8), other), "another module's fault");
        assert!(!caught(&read_at(8), std::ptr::null_mut()), "the compiler is not loaded");
        for kind in [1, 8] {
            let mut r = read_at(8);
            r.ExceptionInformation[0] = kind;
            assert!(!caught(&r, this), "a write or a jump ({kind})");
        }
        let mut r = read_at(8);
        r.ExceptionFlags = 1;
        assert!(!caught(&r, this), "not continuable");
        let mut r = read_at(8);
        r.NumberParameters = 1;
        assert!(!caught(&r, this), "no address given");
        let mut r = read_at(8);
        r.ExceptionCode = 0xE06D_7363_u32 as i32;
        assert!(!caught(&r, this), "a C++ exception");
    }
}
