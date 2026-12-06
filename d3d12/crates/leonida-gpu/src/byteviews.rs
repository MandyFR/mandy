// Portions copied from larp (https://github.com/gamingwithhomie/larp), commit 459db13, GPL-3.0-or-later, by its contributors; modified 2026-12-06 for Mandy.

//! Buffer shader resource views by byte offset.
//!
//! Only a view
//! that ends past a buffer's first 4 GiB goes by byte offset: every other view is made by element, as it
//! always was, so the case that did not remove the device is unchanged.
//!
//! `ID3D12Device::CreateShaderResourceView` places a buffer view by element
//! and, on Microsoft's runtime, takes none that ends past the buffer's
//! first 4 GiB: it removes the device (DXGI_ERROR_INVALID_CALL), with or
//! without the debug layer, for raw, typed and structured views alike
//! (measured on D3D12Core 10.0.26100.9278 and on the Agility SDK's
//! 1.620.2; a raw view ending at byte
//! 0xFFFFFFC0 is taken, one ending at 0xFFFFFFF0 is not; unordered access
//! views are not held to it; vkd3d-proton takes any). A view inside a
//! host copy longer than 4 GiB needs a byte offset; the buffers of pieces
//! are far shorter.
//!
//! `ID3D12Device15::TryCreateShaderResourceView` with
//! `D3D12_SRV_DIMENSION_BUFFER_BYTE_OFFSET` places the view by a 64-bit
//! byte offset and size (Microsoft's `D3D12RevisedCreateViews.md`), is
//! taken anywhere in the buffer, and answers a view it refuses with an
//! error in place of the removal. It needs the Agility SDK's runtime
//! (`apps/leonida/src/agility.rs` names it to the loader) and a driver that reports
//! `D3D12_OPTIONS22.CreateByteOffsetViewsSupported`. Where the device has
//! it a view ending past 4 GiB is made that way; where it has not (vkd3d-proton, which takes any,
//! or a runtime without the Agility SDK), by element as before.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::{GUID, HRESULT, IUnknown, Interface};

/// `ID3D12Device15`.
const DEVICE15: GUID = GUID::from_u128(0x76cff76f_1e9b_4450_8cdc_34f1af788e5b);
/// `D3D12_FEATURE_D3D12_OPTIONS22`.
const OPTIONS22: D3D12_FEATURE = D3D12_FEATURE(65);
/// `D3D12_SRV_DIMENSION_BUFFER_BYTE_OFFSET`.
const BYTE_OFFSET: D3D12_SRV_DIMENSION = D3D12_SRV_DIMENSION(12);

/// `D3D12_SHADER_RESOURCE_VIEW_DESC` with its `D3D12_BUFFER_SRV_BYTE_OFFSET`.
#[repr(C)]
struct Desc {
    format: DXGI_FORMAT,
    dimension: D3D12_SRV_DIMENSION,
    mapping: u32,
    offset: u64,
    size: u64,
    stride: u32,
    flags: D3D12_BUFFER_SRV_FLAGS,
}
const _: () = assert!(size_of::<Desc>() == size_of::<D3D12_SHADER_RESOURCE_VIEW_DESC>());

type TryCreate =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *const Desc, D3D12_CPU_DESCRIPTOR_HANDLE) -> HRESULT;

/// The device as `ID3D12Device15`, with its `TryCreateShaderResourceView`.
struct ByOffset {
    device: IUnknown,
    create: TryCreate,
}
// SAFETY: a D3D12 device is free-threaded.
unsafe impl Send for ByOffset {}
// SAFETY: as above.
unsafe impl Sync for ByOffset {}

/// Asked of the host device once, and said.
fn by_offset(device: &ID3D12Device) -> Option<&'static ByOffset> {
    static BY_OFFSET: OnceLock<Option<ByOffset>> = OnceLock::new();
    BY_OFFSET
        .get_or_init(|| {
            // `D3D12_FEATURE_DATA_D3D12_OPTIONS22`: BOOL ShaderExecutionReorderingActuallyReorders,
            // BOOL CreateByteOffsetViewsSupported, UINT Max1DDispatchSize, UINT Max1DDispatchMeshSize.
            let mut options = [0i32; 4];
            // SAFETY: writes `options` of the given size.
            let asked =
                unsafe { device.CheckFeatureSupport(OPTIONS22, options.as_mut_ptr().cast(), size_of_val(&options) as u32) };
            let supported = asked.is_ok() && options[1] != 0;
            let mut raw: *mut c_void = std::ptr::null_mut();
            // SAFETY: a live device; `raw` takes a reference of its own.
            let device15 = unsafe { device.query(&DEVICE15, &mut raw) }
                .ok()
                .ok()
                .filter(|()| !raw.is_null())
                // SAFETY: the reference `query` gave.
                .map(|()| unsafe { IUnknown::from_raw(raw) });
            tracing::info!(
                device15 = device15.is_some(),
                asked = ?asked.as_ref().err(),
                supported,
                "buffer views by byte offset (ID3D12Device15, D3D12_OPTIONS22): without them a view ending past a \
                 buffer's first 4 GiB is refused by Microsoft's runtime, which removes the device"
            );
            let device = device15.filter(|_| supported)?;
            // `ID3D12Device15` adds RegisterTrimNotificationCallback,
            // UnregisterTrimNotificationCallback and then
            // TryCreateShaderResourceView to `ID3D12Device14`'s methods.
            let index = size_of::<ID3D12Device14_Vtbl>() / size_of::<usize>() + 2;
            // SAFETY: a COM object's first word is its table of methods,
            // which for this interface has more than `index` entries.
            let create = unsafe { *(*device.as_raw().cast::<*const TryCreate>()).add(index) };
            Some(ByOffset { device, create })
        })
        .as_ref()
}

/// Bytes past which Microsoft's runtime refuses a buffer shader resource view made by element.
const FOUR_GIB: u64 = 1 << 32;

/// The bytes of one element of the buffer view `view` of format `format`: 4 for a raw view, the
/// stride of a structured one, the format's size of a typed one; `None` for a typed view of a
/// format whose size is not known.
fn element_of(format: DXGI_FORMAT, view: &D3D12_BUFFER_SRV) -> Option<u64> {
    if view.Flags.0 & D3D12_BUFFER_SRV_FLAG_RAW.0 != 0 {
        Some(4)
    } else if view.StructureByteStride > 0 {
        Some(u64::from(view.StructureByteStride))
    } else {
        match crate::resource::element(format.0 as u32) {
            Some((bytes, 1)) if bytes > 0 => Some(bytes),
            _ => None,
        }
    }
}

/// The byte offset and size of a view of `count` elements of `element` bytes from element `first`
/// when it ends past the first 4 GiB of its buffer, which only a byte offset places; `None` when it
/// ends inside them or when a product overflows 64 bits (made by element, as before). Pure, for
/// testing.
fn past_4gib(first: u64, count: u32, element: u64) -> Option<(u64, u64)> {
    let end = first.checked_add(u64::from(count))?.checked_mul(element)?;
    (end > FOUR_GIB).then_some(())?;
    Some((first.checked_mul(element)?, u64::from(count).checked_mul(element)?))
}

/// A raw view of nothing into the slot `at`: what a view the runtime refused leaves, in place of
/// the descriptor the slot held, which may name a resource since freed.
fn null_view(device: &ID3D12Device, at: D3D12_CPU_DESCRIPTOR_HANDLE) {
    let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_TYPELESS,
        ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Buffer: D3D12_BUFFER_SRV { NumElements: 1, Flags: D3D12_BUFFER_SRV_FLAG_RAW, ..Default::default() },
        },
    };
    // SAFETY: a slot of a heap of ours; a null resource is allowed with a desc.
    unsafe { device.CreateShaderResourceView(None::<&ID3D12Resource>, Some(&desc), at) };
}

/// The buffer view `desc` (dimension BUFFER) of `buffer` into the slot `at`: by element, as
/// `CreateShaderResourceView` takes it, unless it ends past the buffer's first 4 GiB, where
/// Microsoft's runtime removes the device; there by byte offset when the device has it
/// ([`by_offset`]), else by element as before. A view the runtime refuses by byte offset leaves
/// the slot a null view, said once.
pub(crate) fn srv(
    device: &ID3D12Device,
    buffer: &ID3D12Resource,
    desc: &D3D12_SHADER_RESOURCE_VIEW_DESC,
    at: D3D12_CPU_DESCRIPTOR_HANDLE,
) {
    // SAFETY: the caller's view is a buffer's.
    let view = unsafe { desc.Anonymous.Buffer };
    let placed = element_of(desc.Format, &view)
        .and_then(|e| past_4gib(view.FirstElement, view.NumElements, e))
        .and_then(|bytes| Some((bytes, by_offset(device)?)));
    let Some(((offset, size), by_offset)) = placed else {
        // SAFETY: a live buffer and a slot of a heap of ours.
        unsafe { device.CreateShaderResourceView(buffer, Some(desc), at) };
        return;
    };
    let by_bytes = Desc {
        format: desc.Format,
        dimension: BYTE_OFFSET,
        mapping: desc.Shader4ComponentMapping,
        offset,
        size,
        stride: view.StructureByteStride,
        flags: view.Flags,
    };
    // SAFETY: the device's own method, a live buffer, a slot of a heap of ours.
    let made = unsafe { (by_offset.create)(by_offset.device.as_raw(), buffer.as_raw(), &by_bytes, at) };
    if made.is_err() {
        null_view(device, at);
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                error = %windows::core::Error::from(made),
                format = desc.Format.0,
                offset = format_args!("{:#x}", by_bytes.offset),
                size = format_args!("{:#x}", by_bytes.size),
                stride = by_bytes.stride,
                flags = by_bytes.flags.0,
                "buffer view by byte offset: refused, its slot is made a null view"
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a view ending past 4 GiB changes path. One measurement found one ending at byte 0xFFFFFFC0 taken
    /// and one ending at 0xFFFFFFF0 refused; the views ending between those and 4 GiB stay on the
    /// old path, as they always were (their refusal, if any, is not changed here).
    #[test]
    fn only_a_view_past_4_gib_goes_by_byte_offset() {
        assert_eq!(past_4gib(0, 1 << 30, 4), None, "exactly 4 GiB: by element, as before");
        assert_eq!(past_4gib(0, (1 << 30) + 1, 4), Some((0, ((1 << 30) + 1) * 4)));
        assert_eq!(past_4gib(0, 16, 4), None);
        assert_eq!(past_4gib((1 << 30) - 8, 16, 4), Some((((1 << 30) - 8) * 4, 64)), "begins inside, ends past");
        assert_eq!(past_4gib(1 << 40, 1, 4), Some((1 << 42, 4)));
        assert_eq!(past_4gib(u64::MAX, 1, 4), None, "overflow: the old path");
        assert_eq!(past_4gib(1 << 62, 1, 4), None, "overflow of the product: the old path");
    }

    fn raw() -> D3D12_BUFFER_SRV {
        D3D12_BUFFER_SRV { FirstElement: 0, NumElements: 1, StructureByteStride: 0, Flags: D3D12_BUFFER_SRV_FLAG_RAW }
    }

    /// The element size of the three kinds of buffer view.
    #[test]
    fn the_element_of_a_view() {
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_UNKNOWN};
        assert_eq!(element_of(DXGI_FORMAT_R32_TYPELESS, &raw()), Some(4));
        let structured = D3D12_BUFFER_SRV { StructureByteStride: 48, Flags: D3D12_BUFFER_SRV_FLAGS(0), ..raw() };
        assert_eq!(element_of(DXGI_FORMAT_UNKNOWN, &structured), Some(48));
        let typed = D3D12_BUFFER_SRV { Flags: D3D12_BUFFER_SRV_FLAGS(0), ..raw() };
        assert_eq!(element_of(DXGI_FORMAT_UNKNOWN, &typed), None);
    }
}
