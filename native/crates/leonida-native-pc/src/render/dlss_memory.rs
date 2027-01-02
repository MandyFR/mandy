//! The memory DLSS works in is made here (`docs/PC_RENDER.md`, "What lies beside the card, and on it").
//!
//! NVIDIA's library makes the textures and buffers of a feature for itself, and Direct3D counts them as anybody's that shaders write: less than what is
//! drawn into, so a full card loses them before the engine's pictures, and then the upscaler reads its own history over the bus. And the log had them under
//! "unknown". The library takes two functions in a feature's parameters, one that makes such a thing and one that lets go of it. With ours they count as much as what is drawn into
//! ([`card::stays`]), and have a name and a size ([`Kind::Upscaler`]). What is asked for is what it would have made: the same description, state and heap, and it goes
//! when the library says so.
//!
//! For DLSS and Ray Reconstruction, and for DLSS frame generation where we ask for it ourselves. `LEONIDA_NATIVE_DLSS_MEMORY=0`: the library makes its own. (Origin: NOTICE.md.)
use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{IUnknown, Interface};

use super::card;
use super::dlss::Map;
use super::ours::{self, Kind};

/// The device the library began with.
static DEVICE: OnceLock<ID3D12Device> = OnceLock::new();

/// The library has begun on this device. (It does so once in a program.)
pub(super) fn begins(device: &ID3D12Device) {
    let _ = DEVICE.set(device.clone());
}

/// A feature is about to be made with these parameters: the library is to ask us for its memory.
pub(super) fn give(map: Map) {
    static ON: OnceLock<bool> = OnceLock::new();
    if DEVICE.get().is_some() && *ON.get_or_init(|| super::stays_on("LEONIDA_NATIVE_DLSS_MEMORY")) {
        tell(map);
    }
}

fn tell(map: Map) {
    map.pointer(c"ResourceAllocCallback", allocate as *const c_void);
    map.pointer(c"ResourceReleaseCallback", release as *const c_void);
}

/// `PFN_NVSDK_NGX_D3D12_ResourceAllocCallback`. Nothing at `out`: there is no such thing to be had, and the library says so to who made the feature.
extern "C" fn allocate(desc: *const D3D12_RESOURCE_DESC, state: i32, heap: *const D3D12_HEAP_PROPERTIES, out: *mut *mut c_void) {
    if out.is_null() {
        return;
    }
    // SAFETY: the library's place for the answer, and what it describes, there for the call.
    let (asked, device) = unsafe {
        out.write(std::ptr::null_mut());
        (desc.as_ref().zip(heap.as_ref()), DEVICE.get())
    };
    let (Some((desc, heap)), Some(device)) = (asked, device) else { return };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation by the library's own words; a plain question.
    let (said, bytes) = unsafe {
        let said = device.CreateCommittedResource(heap, D3D12_HEAP_FLAG_NONE, desc, D3D12_RESOURCE_STATES(state), None, &mut made);
        (said, device.GetResourceAllocationInfo(0, &[*desc]).SizeInBytes)
    };
    let Some(made) = made else {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!("DLSS: there is no memory for a part of it ({bytes} bytes): {said:?}");
        }
        return;
    };
    let on_card = heap.Type == D3D12_HEAP_TYPE_DEFAULT || heap.Type == D3D12_HEAP_TYPE_CUSTOM && heap.MemoryPoolPreference == D3D12_MEMORY_POOL_L1;
    ours::counted(if on_card { Kind::Upscaler } else { Kind::Written }, &made, if bytes == u64::MAX { desc.Width } else { bytes });
    if on_card {
        card::stays(device, &made, false);
    }
    // SAFETY: as above. (The reference is the library's from here on.)
    unsafe { out.write(made.into_raw()) };
}

/// `PFN_NVSDK_NGX_ResourceReleaseCallback`. (As the library lets go of its own: who ends a feature waits for the card first, [`super::left`].)
extern "C" fn release(made: *mut c_void) {
    if !made.is_null() {
        // SAFETY: what [`allocate`] gave away, once.
        drop(unsafe { IUnknown::from_raw(made) });
    }
}

#[cfg(test)]
#[path = "dlss_memory_tests.rs"]
mod tests;
