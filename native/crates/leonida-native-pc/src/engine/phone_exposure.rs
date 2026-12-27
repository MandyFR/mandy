//! Preserve adaptation while the in-game phone opens and closes.
//! From a GPL-3.0-or-later port (NOTICE.md).

use std::sync::atomic::{AtomicUsize, Ordering};

use super::{image, patch_pair};

static IMAGE_BASE: AtomicUsize = AtomicUsize::new(0);

type Resolve = unsafe extern "system" fn(*const u8, u32) -> i32;
type Request = unsafe extern "system" fn(u32);

// The title clears the index and strength with a single unaligned 64-bit store.
#[repr(C, packed)]
struct Modifier {
    index: i32,
    strength: f32,
}

unsafe fn resolve(base: usize, hash: u32) -> i32 {
    // SAFETY: the installer verified the resolver and its table reference.
    let lookup: Resolve = unsafe { std::mem::transmute(base + site::LOOKUP) };
    unsafe { lookup((base + site::MODIFIER_TABLE) as *const u8, hash) }
}

unsafe fn request(base: usize, frames: Option<u32>) {
    if let Some(frames) = frames {
        // SAFETY: the installer verified the exposure request function.
        let setter: Request = unsafe { std::mem::transmute(base + site::EXPOSURE_REQUEST) };
        unsafe { setter(frames) };
    }
}

unsafe extern "system" fn set(hash: u32) {
    let base = IMAGE_BASE.load(Ordering::Acquire);
    // SAFETY: verified image and script-thread ownership match the original entry.
    unsafe {
        let index = resolve(base, hash);
        ((base + site::MODIFIER_INDEX) as *mut i32).write_volatile(index);
        ((base + site::MODIFIER_SECONDARY) as *mut i32).write_volatile(site::UNSET);
        request(base, site::request_on_set(hash, index));
    }
}

unsafe extern "system" fn clear() {
    let base = IMAGE_BASE.load(Ordering::Acquire);
    // SAFETY: verified image and script-thread ownership match the original entry.
    unsafe {
        let index = ((base + site::MODIFIER_INDEX) as *const i32).read_volatile();
        let frames = site::request_on_clear(index, || resolve(base, site::PHONE));
        ((base + site::MODIFIER_INDEX) as *mut Modifier).write_volatile(Modifier {
            index: site::UNSET,
            strength: 1.0,
        });
        ((base + site::MODIFIER_SECONDARY) as *mut i32).write_volatile(site::UNSET);
        ((base + site::MODIFIER_TRANSITION) as *mut u8).write_volatile(0);
        request(base, frames);
    }
}

/// # Safety
/// As for the engine installer. The title is idle and the hash identifies its layout.
pub(super) unsafe fn install(hash: &str, base: usize) -> Result<(), String> {
    if hash != image::BUILD || base == 0 || !super::enabled("LEONIDA_NATIVE_PHONE_EXPOSURE") {
        return Ok(());
    }
    if let Some(rva) = site::signature_mismatch(|rva, code| image::matches(base, rva, code)) {
        tracing::warn!(
            "phone exposure: unexpected code at title+{rva:#x}, keeping original transitions"
        );
        return Ok(());
    }
    IMAGE_BASE.store(base, Ordering::Release);
    // SAFETY: both entry bodies and the two callees are verified above.
    unsafe {
        patch_pair::replace(
            base,
            "phone exposure",
            [
                (site::SET, &site::SET_HEAD),
                (site::CLEAR, &site::CLEAR_HEAD),
            ],
            [set as *const () as usize, clear as *const () as usize],
        )
    }
}

mod site {
    //! Build identity and reset decisions for the script modifier transitions.

    pub const SET: usize = 0x3c23680;
    pub const CLEAR: usize = 0x3c35f40;
    pub const LOOKUP: usize = 0x682040;
    pub const EXPOSURE_REQUEST: usize = 0x5b7d8f0;

    pub const MODIFIER_TABLE: usize = 0xab468c0;
    pub const MODIFIER_INDEX: usize = 0xab4bb04;
    pub const MODIFIER_SECONDARY: usize = 0xab4bb0c;
    pub const MODIFIER_TRANSITION: usize = 0xab4bb18;

    pub const PHONE: u32 = 0x89fc4a95;
    pub const UNSET: i32 = -1;
    pub const RESET_FRAMES: u32 = 3;

    const SET_ENTRY: &[u8] = &[
        0x48, 0x83, 0xec, 0x28, 0x89, 0xca, 0x48, 0x8d, 0x0d, 0x33, 0x32, 0xf2, 0x06, 0xe8, 0xae,
        0xe9, 0xa5, 0xfc, 0x89, 0x05, 0x6c, 0x84, 0xf2, 0x06, 0xc7, 0x05, 0x6a, 0x84, 0xf2, 0x06,
        0xff, 0xff, 0xff, 0xff, 0xb9, 0x03, 0x00, 0x00, 0x00, 0x48, 0x83, 0xc4, 0x28, 0xe9, 0x40,
        0xa2, 0xf5, 0x01,
    ];
    const CLEAR_ENTRY: &[u8] = &[
        0x48, 0xb8, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x80, 0x3f, 0xb9, 0x03, 0x00, 0x00, 0x00,
        0x48, 0x89, 0x05, 0xae, 0x5b, 0xf1, 0x06, 0xc7, 0x05, 0xac, 0x5b, 0xf1, 0x06, 0xff, 0xff,
        0xff, 0xff, 0xc6, 0x05, 0xb1, 0x5b, 0xf1, 0x06, 0x00, 0xe9, 0x84, 0x79, 0xf4, 0x01,
    ];

    pub const SET_HEAD: [u8; 6] = [0x48, 0x83, 0xec, 0x28, 0x89, 0xca];
    pub const CLEAR_HEAD: [u8; 10] = [0x48, 0xb8, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x80, 0x3f];
    const SIGNATURES: [(usize, &[u8]); 4] = [
        (SET, SET_ENTRY),
        (CLEAR, CLEAR_ENTRY),
        (
            LOOKUP,
            &[
                0x56, 0x48, 0x83, 0xec, 0x20, 0x48, 0x89, 0xce, 0xe8, 0xd3, 0x2c, 0xe1, 0xff,
            ],
        ),
        (
            EXPOSURE_REQUEST,
            &[0x89, 0x0d, 0x0a, 0xbf, 0xad, 0x01, 0xc3],
        ),
    ];

    pub fn signature_mismatch(mut matches: impl FnMut(usize, &[u8]) -> bool) -> Option<usize> {
        SIGNATURES
            .into_iter()
            .find_map(|(rva, bytes)| (!matches(rva, bytes)).then_some(rva))
    }

    pub fn request_on_set(hash: u32, selected: i32) -> Option<u32> {
        (hash != PHONE || selected == UNSET).then_some(RESET_FRAMES)
    }

    pub fn request_on_clear(selected: i32, phone_index: impl FnOnce() -> i32) -> Option<u32> {
        (selected == UNSET || selected != phone_index()).then_some(RESET_FRAMES)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn rejects_changed_instructions_anywhere_in_the_checked_sites() {
            let mut image = SIGNATURES.map(|(rva, bytes)| (rva, bytes.to_vec()));
            let check = |image: &[(usize, Vec<u8>)]| {
                signature_mismatch(|rva, expected| {
                    image
                        .iter()
                        .any(|(address, bytes)| *address == rva && bytes == expected)
                })
            };
            assert_eq!(check(&image), None);
            for i in 0..image.len() {
                let byte = image[i].1.len() - 1;
                image[i].1[byte] ^= 1;
                assert_eq!(check(&image), Some(image[i].0));
                image[i].1[byte] ^= 1;
            }
        }

        #[test]
        fn opening_and_closing_the_phone_leave_in_progress_adaptation_alone() {
            let phone_index = 42;
            for counter in 0..=RESET_FRAMES {
                let after_open = request_on_set(PHONE, phone_index).unwrap_or(counter);
                let after_close =
                    request_on_clear(phone_index, || phone_index).unwrap_or(after_open);
                assert_eq!(after_open, counter);
                assert_eq!(after_close, counter);
            }
        }

        #[test]
        fn unrelated_and_unresolved_modifiers_keep_the_original_request() {
            assert_eq!(request_on_set(1, 42), Some(RESET_FRAMES));
            assert_eq!(request_on_set(PHONE, UNSET), Some(RESET_FRAMES));
            assert_eq!(request_on_clear(2, || 42), Some(RESET_FRAMES));
            assert_eq!(request_on_clear(2, || UNSET), Some(RESET_FRAMES));
            assert_eq!(
                request_on_clear(UNSET, || panic!("there is no active modifier")),
                Some(RESET_FRAMES)
            );
        }
    }
}
