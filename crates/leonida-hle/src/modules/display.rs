//! The display and what the system shell does for a title: HDR mode, screen
//! timeout deferrals, launching URIs, screenshots.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::{c_char, c_void};

use super::xgameruntime::{
    Guid, HRESULT, Interface, Methods, NOT_SUPPORTED, Object, add_ref, missing, put, text,
};

/// HDR mode; asked for with this interface id since 2020.
pub const HDR_PROVIDER: Guid = Guid::new(
    0x03f0_fe74,
    0xfdd9,
    0x4e5c,
    [0xb6, 0x30, 0xf9, 0x33, 0x9c, 0x47, 0xac, 0xc5],
);
pub const HDR_IID: Guid = Guid::new(
    0x35f0_7670,
    0x706e,
    0x4bfb,
    [0x94, 0x76, 0x09, 0x07, 0x98, 0xc5, 0xeb, 0xf3],
);
/// Launching URIs and screen timeout deferrals; the interface id is the
/// provider's.
pub const SHELL: Guid = Guid::new(
    0x1b33_9674,
    0x328d,
    0x4283,
    [0xa2, 0x00, 0x31, 0x71, 0xf1, 0x8d, 0x36, 0x39],
);
/// Screenshots and clips.
pub const CAPTURE_PROVIDER: Guid = Guid::new(
    0xa4f1_aee2,
    0x4bf1,
    0x4485,
    [0xb0, 0x08, 0xa7, 0xc2, 0x6d, 0x52, 0xac, 0x27],
);
/// As the title (2026) asks for it; it calls 0x28 (take a
/// screenshot) with the public API's arguments.
pub const CAPTURE_IID_2026: Guid = Guid::new(
    0x22e6_72d7,
    0xb4e3,
    0x406c,
    [0xbd, 0x50, 0x8f, 0x0d, 0x25, 0x23, 0x6f, 0x9e],
);

pub static HDR_OBJECT: Object = Object::new("hdr", &HDR_VTABLE);
pub static SHELL_OBJECT: Object = Object::new("shell", &SHELL_VTABLE);
pub static CAPTURE_OBJECT: Object = Object::new("capture", &CAPTURE_VTABLE);

pub const INTERFACES: &[Interface] = &[
    (HDR_PROVIDER, HDR_IID, &HDR_OBJECT),
    (SHELL, SHELL, &SHELL_OBJECT),
    (CAPTURE_PROVIDER, CAPTURE_IID_2026, &CAPTURE_OBJECT),
];

type This = *const Object;

/// 1: enabled (HDR10 when `LEONIDA_HDR=1` and the display is in HDR), 2: disabled (SDR), which it also is once the swap
/// chain has refused HDR10.
extern "system" fn try_enable_hdr(_: This, preference: u32, info: *mut c_void) -> u32 {
    if let Some([min, max, max_full]) = leonida_gpu::hdr::title_display_info() {
        if !info.is_null() {
            // XDisplayHdrModeInfo: { f32 minToneMapLuminance, maxToneMapLuminance, maxFullFrameToneMapLuminance }
            // SAFETY: title-provided out struct of 3 f32s.
            unsafe {
                let out = info.cast::<[f32; 3]>();
                out.write([min, max, max_full]);
            }
        }
        tracing::info!(preference, min, max, max_full, "HDR mode: enabled (HDR10)");
        return 1;
    }
    if !info.is_null() {
        // SAFETY: title-provided out struct of 3 f32s.
        unsafe { info.cast::<[f32; 3]>().write(SDR_RANGE) };
    }
    tracing::debug!(preference, "HDR mode: disabled (SDR presentation)");
    2
}

/// What `XDisplayHdrModeInfo` holds when HDR is declined, `[min, max, max full frame]` in nits:
/// an SDR display's range, chosen and not measured. The title's memory was left as it was, so its
/// tone mapping could read what stood there. Adapted from a GPL-3.0-or-later port (docs/credits.md).
const SDR_RANGE: [f32; 3] = [0.0, 100.0, 100.0];

/// Nothing launches URIs for the title: no store, browser or console app
/// exists here, and the console's are online services.
extern "system" fn launch_uri(_: This, _user: *const c_void, uri: *const c_char) -> HRESULT {
    tracing::debug!(uri = text(uri).unwrap_or_default(), "URI: not launched");
    NOT_SUPPORTED
}

/// A deferral keeps the host display on, as on the console, through a
/// power request; the handle is that request.
extern "system" fn acquire_deferral(_: This, out: *mut *mut c_void) -> HRESULT {
    use windows_sys::Win32::System::Power::{
        PowerCreateRequest, PowerRequestDisplayRequired, PowerSetRequest,
    };
    use windows_sys::Win32::System::Threading::{
        POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT,
    };
    if out.is_null() {
        return super::xasync::E_INVALIDARG;
    }
    let mut reason: Vec<u16> = "Title display deferral\0".encode_utf16().collect();
    let mut context = REASON_CONTEXT {
        Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
        ..Default::default()
    };
    context.Reason.SimpleReasonString = reason.as_mut_ptr();
    // SAFETY: a valid context; the string is copied by the call.
    let request = unsafe { PowerCreateRequest(&context) };
    if request as isize == -1 {
        return last_error();
    }
    // SAFETY: the request we just created.
    if unsafe { PowerSetRequest(request, PowerRequestDisplayRequired) } == 0 {
        let hr = last_error();
        // SAFETY: as above; not handed out.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(request) };
        return hr;
    }
    put(out, request)
}

extern "system" fn close_deferral(_: This, handle: *mut c_void) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Power::{PowerClearRequest, PowerRequestDisplayRequired};
    if !handle.is_null() {
        // SAFETY: a request from `acquire_deferral`.
        unsafe {
            PowerClearRequest(handle, PowerRequestDisplayRequired);
            CloseHandle(handle);
        }
    }
}

fn last_error() -> HRESULT {
    // SAFETY: no preconditions.
    let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
    (0x8007_0000 | (code & 0xffff)) as i32
}

/// `XAppCaptureTakeScreenshot`, with which photo mode takes its photos: the picture on the screen, written to the player's
/// Pictures (`leonida_gpu::photo`). `XAppCaptureTakeScreenshotResult` names it: 250 bytes of text, then the formats it is in
/// as 32 bits.
// shortcut: nothing reads a screenshot back; what lists the console's own (the title does not) finds none.
extern "system" fn take_screenshot(_: This, _user: *const c_void, result: *mut c_void) -> HRESULT {
    use std::sync::atomic::{AtomicU32, Ordering};
    const FORMATS_AT: usize = 252;
    const SDR: u32 = 1;
    static TAKEN: AtomicU32 = AtomicU32::new(0);
    if !leonida_gpu::photo::on() {
        tracing::debug!("screenshot: not taken (LEONIDA_PHOTOS)");
        return NOT_SUPPORTED;
    }
    leonida_gpu::photo::ask();
    let n = TAKEN.fetch_add(1, Ordering::Relaxed) + 1;
    if !result.is_null() {
        let name = format!("photo-{n}\0");
        // SAFETY: the title's result structure, laid out as above; the name is far shorter than its place.
        unsafe {
            result.cast::<u8>().copy_from_nonoverlapping(name.as_ptr(), name.len());
            result.cast::<u8>().add(FORMATS_AT).cast::<u32>().write_unaligned(SDR);
        }
    }
    tracing::info!(n, "screenshot: the title takes a photo");
    super::xgameruntime::S_OK
}

static HDR_VTABLE: Methods<5> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    missing::<3> as *const (),
    try_enable_hdr as *const (), // 0x20
]);

static SHELL_VTABLE: Methods<6> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    launch_uri as *const (),       // 0x18
    acquire_deferral as *const (), // 0x20
    close_deferral as *const (),   // 0x28
]);

static CAPTURE_VTABLE: Methods<6> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    missing::<3> as *const (),    // 0x18 diagnostic screenshot
    missing::<4> as *const (),    // 0x20 diagnostic clip
    take_screenshot as *const (), // 0x28
]);

#[cfg(test)]
mod photo_tests {
    /// The title is told a name that ends and one format, inside the structure it gives.
    #[test]
    fn a_photo_is_taken_and_named() {
        let mut out = [0xAAu8; 260];
        assert_eq!(super::take_screenshot(std::ptr::null(), std::ptr::null(), out.as_mut_ptr().cast()), 0);
        let end = out.iter().position(|&b| b == 0).expect("a name that ends");
        assert!(out[..end].starts_with(b"photo-") && end < 250);
        assert_eq!(out[252..256], 1u32.to_le_bytes());
        assert_eq!(out[256..], [0xAA; 4]);
        assert_eq!(super::take_screenshot(std::ptr::null(), std::ptr::null(), std::ptr::null_mut()), 0);
    }
}

#[cfg(test)]
mod sdr_tests {
    use super::{SDR_RANGE, try_enable_hdr};

    #[test]
    fn declined_hdr_gives_the_title_an_sdr_range() {
        if leonida_gpu::hdr::display_info().is_some() {
            return; // LEONIDA_HDR=1 on an HDR display: the other way.
        }
        let mut out = [-1.0f32; 3];
        assert_eq!(try_enable_hdr(std::ptr::null(), 1, out.as_mut_ptr().cast()), 2);
        assert_eq!(out, SDR_RANGE);
        assert_eq!(try_enable_hdr(std::ptr::null(), 1, std::ptr::null_mut()), 2);
    }
}
