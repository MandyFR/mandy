//! A pointer slot of a loaded image, for a hook placed in it before the
//! title runs: checking that the slot is writable data and that the code it
//! names is code, reading it, and replacing it.
//!
//! Ported from VODKA (skuza-oss/vodka, GPL-3.0-or-later): the slot checks
//! and the two calls beside them.

use std::ffi::c_void;

use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};

use crate::windows::LoadedImage;

/// `IMAGE_SCN_MEM_EXECUTE`: the section holds code.
const SCN_MEM_EXECUTE: u32 = 0x2000_0000;

/// Why an address in an image could not be used for a hook.
#[derive(Debug, thiserror::Error)]
pub enum SlotError {
    #[error("{rva:#x} is outside the image")]
    OutsideImage { rva: u32 },
    #[error("the pointer slot at {rva:#x} is not 8-byte aligned")]
    Misaligned { rva: u32 },
    #[error("the pointer slot at {rva:#x} is not in a data section")]
    NotData { rva: u32 },
    #[error("{rva:#x} is not in a code section")]
    NotCode { rva: u32 },
    #[error("the page of the slot at {rva:#x} could not be made writable: {error}")]
    Unwritable { rva: u32, error: std::io::Error },
}

/// Writes `value` into the 8-byte slot, making its page writable for the
/// write and restoring the protection afterwards.
fn write_slot(slot: *mut usize, rva: u32, value: usize) -> Result<(), SlotError> {
    let mut old = 0;
    // SAFETY: the slot lies inside the image, and the protection is put
    // back as it was.
    if unsafe { VirtualProtect(slot as *const c_void, 8, PAGE_READWRITE, &mut old) } == 0 {
        return Err(SlotError::Unwritable {
            rva,
            error: std::io::Error::last_os_error(),
        });
    }
    // SAFETY: inside the image, now writable, 8-byte aligned by
    // [`LoadedImage::pointer_slot`].
    unsafe { slot.write_volatile(value) };
    let mut ignored = 0;
    // SAFETY: restoring the protection just changed.
    unsafe { VirtualProtect(slot as *const c_void, 8, old, &mut ignored) };
    Ok(())
}

impl LoadedImage {
    /// Whether `len` bytes at `rva` are in one section, and whether that
    /// section is code; `None` when they lie in no section.
    fn in_code(&self, rva: u32, len: u32) -> Option<bool> {
        self.info().sections.iter().find_map(|section| {
            let end = section.rva.checked_add(section.virtual_size)?;
            (rva >= section.rva && rva.checked_add(len)? <= end)
                .then_some(section.characteristics & SCN_MEM_EXECUTE != 0)
        })
    }

    /// The slot at `rva`, checked to be 8 bytes inside the image, aligned
    /// and in a data section.
    fn pointer_slot(&self, rva: u32) -> Result<*mut usize, SlotError> {
        if !rva
            .checked_add(8)
            .is_some_and(|end| end <= self.info().size_of_image)
        {
            return Err(SlotError::OutsideImage { rva });
        }
        if !rva.is_multiple_of(8) {
            return Err(SlotError::Misaligned { rva });
        }
        if self.in_code(rva, 8) != Some(false) {
            return Err(SlotError::NotData { rva });
        }
        Ok((self.base() + rva as usize) as *mut usize)
    }

    /// The address of the code at `rva`, in a code section.
    pub fn code_address(&self, rva: u32) -> Result<usize, SlotError> {
        if rva >= self.info().size_of_image {
            return Err(SlotError::OutsideImage { rva });
        }
        if self.in_code(rva, 1) != Some(true) {
            return Err(SlotError::NotCode { rva });
        }
        Ok(self.base() + rva as usize)
    }

    /// The pointer in the slot at `rva`, read before a hook is placed there.
    ///
    /// # Safety
    ///
    /// No title thread runs yet, and the slot's page is readable.
    pub unsafe fn read_pointer(&self, rva: u32) -> Result<usize, SlotError> {
        let slot = self.pointer_slot(rva)?;
        // SAFETY: forwarded from the caller.
        Ok(unsafe { slot.read_volatile() })
    }

    /// Puts `pointer` in the slot at `rva`, for a hook placed before the
    /// title runs.
    ///
    /// # Safety
    ///
    /// No title thread runs yet.
    pub unsafe fn write_pointer(&self, rva: u32, pointer: usize) -> Result<(), SlotError> {
        let slot = self.pointer_slot(rva)?;
        write_slot(slot, rva, pointer)
    }
}
