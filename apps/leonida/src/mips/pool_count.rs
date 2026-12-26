//! What a streaming job gives back to the title's count of its stream pool, and the first of a class's entries.
//!
//! A job gives back the 64 KiB pages it had set aside less the small ranges handed out for it. The pages are counted by the
//! console's blocks and the small ranges at their own size, so the small ones can come to more. The title's release takes a
//! count with no sign and stops the title (`0x80000003` at +0x221C150) at one larger than what the pool has in use: a number
//! below 0 was one. The missing bytes are owed now, and the next ones given back pay for them, so the count ends where the
//! memory handed out is.
//!
//! The function that adds a texture to a job takes from an entry's end the end of the entry before it, where a class's
//! entries lie one behind another, and does so for the first entry too: the index before it is 0xFFFF_FFFF, and the read is
//! 8 GB past the class (`0xC0000005` at +0xFD193). A job only comes there with the first
//! entry where the level it asks for is the one that is there, so what it gives back is nothing: 0 now. (The class's whole
//! length would be taken from the pool's count with no page given back.)
// Adapted: see docs/credits.md.

use std::sync::atomic::{AtomicU64, Ordering};

use leonida_game::mips::Mips;

/// Bytes the stream pool's count is short of what is handed out.
static OWED: AtomicU64 = AtomicU64::new(0);

/// What a job gives back as its reads are issued: the pages it had set aside for whole ranges, less the small ranges handed
/// out for it. Below 0 where those came to more.
pub(super) fn job_gives(pages: i32, small: i32) -> i64 {
    (i64::from(pages) << 16) - i64::from(small)
}

/// The bytes the title is asked to release as `gives` are given back (taken, below 0).
pub(super) fn settle(gives: i64) -> u64 {
    if gives < 0 {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::info!(
                "mips: a streaming job's small textures came to {} bytes more than it had set aside; the next textures \
                 given back pay for them (said once)",
                gives.unsigned_abs()
            );
        });
    }
    settle_with(&OWED, gives)
}

/// What of `gives` is released once `owed` is paid from it; what is still short is owed.
fn settle_with(owed: &AtomicU64, gives: i64) -> u64 {
    let left = |owed: u64| i128::from(gives) - i128::from(owed);
    // (The number is all there is to it: no memory goes with it.)
    let paid = |owed| Some(u64::try_from(-left(owed)).unwrap_or(0));
    let before = owed.fetch_update(Ordering::Relaxed, Ordering::Relaxed, paid).unwrap_or_else(|owed| owed);
    u64::try_from(left(before)).unwrap_or(0)
}

/// What stands in for the title's instructions, called there: its return address lies between RSP and the title's flag.
const GUARDED: [u8; 28] = [
    0x80, 0x7C, 0x24, 0x36, 0x00, // cmp byte [rsp+36h], 0: laid out one behind another?
    0x74, 0x0F, // je out
    0x45, 0x85, 0xF6, // test r14d, r14d: the first entry?
    0x74, 0x0B, // jz first
    0x45, 0x8D, 0x46, 0xFF, // lea r8d, [r14-1]
    0x66, 0x47, 0x2B, 0x4C, 0x47, 0x18, // sub r9w, [r15+r8*2+18h]
    0xC3, // out: ret
    0x66, 0x45, 0x31, 0xC9, // first: xor r9w, r9w
    0xC3, // ret
];

/// Has the first entry left alone in the image at `base`; without it the title is as it was.
///
/// # Safety
/// `m` is the table of the image mapped at `base`, and no title code runs yet.
pub(super) unsafe fn first_range(m: &Mips, base: usize) {
    let f = &m.first_range;
    // SAFETY: whole instructions of this exact image that no branch enters but at the first (a test reads the function),
    // compared before they are changed; the stub does what they did.
    match unsafe { leonida_loader::call_stub(base + f.rva, &f.entry, &GUARDED) } {
        Ok(()) => tracing::debug!("hook: the first entry's range at title+{:#x} (mips)", f.rva),
        Err(e) => tracing::warn!("mips: the first entry's range at title+{:#x} left as the title has it: {e}", f.rva),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    #[test]
    fn a_job_whose_small_ranges_pass_its_pages_has_bytes_to_take() {
        assert_eq!(job_gives(3, 0x1_1000), 0x1_F000);
        assert_eq!(job_gives(1, 0x1_1000), -0x1000);
        assert_eq!(job_gives(0, -0x3000), 0x3000);
        assert_eq!(job_gives(0x8000, 0), 0x8000_0000, "past 2 GB of pages");
    }

    /// The title's count, which stops the title below 0, against what is really handed out.
    #[test]
    fn the_next_bytes_given_back_pay_and_the_count_ends_right() {
        let owed = AtomicU64::new(0);
        let (mut used, mut held) = (0x1_0000u64, 0x1_1000i64);
        for (gives, still) in [(-0x1000, 0x1000), (0x800, 0x800), (0x3000, 0), (0x5000, 0)] {
            used = used.checked_sub(settle_with(&owed, gives)).expect("the title's stop");
            assert_eq!(owed.load(Ordering::Relaxed), still, "after {gives:#x}");
            // (The first is the job's own: one page set aside, 0x11000 bytes handed out.)
            held -= gives.max(0);
        }
        assert_eq!(i64::try_from(used).unwrap(), held);
        assert_eq!((settle_with(&owed, -5), settle_with(&owed, 0), settle_with(&owed, -7)), (0, 0, 0));
        assert_eq!((settle_with(&owed, 13), owed.load(Ordering::Relaxed)), (1, 0));
    }

    /// The stub with the registers and the stack the title has there: `(entry, class, end, one behind another) -> range`.
    #[test]
    fn the_first_entry_has_nothing_before_it_and_the_others_what_they_had() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        const BEFORE: [u8; 27] = [
            0x41, 0x56, 0x41, 0x57, // push r14; push r15
            0x48, 0x83, 0xEC, 0x38, // sub rsp, 38h
            0x49, 0x89, 0xCE, 0x49, 0x89, 0xD7, // mov r14, rcx; mov r15, rdx
            0x44, 0x88, 0x4C, 0x24, 0x2E, // mov [rsp+2Eh], r9b
            0x4D, 0x89, 0xC1, // mov r9, r8
            0xE8, 0x0D, 0x00, 0x00, 0x00, // call the stub
        ];
        const AFTER: [u8; 13] = [
            0x41, 0x0F, 0xB7, 0xC1, // movzx eax, r9w
            0x48, 0x83, 0xC4, 0x38, 0x41, 0x5F, 0x41, 0x5E, 0xC3, // add rsp, 38h; pop r15; pop r14; ret
        ];
        let all = [&BEFORE[..], &AFTER, &GUARDED].concat();
        type Range = unsafe extern "system" fn(u64, *const u16, u64, u64) -> u32;
        // The ends from +0x18 of the class.
        let mut class = [0u16; 16];
        class[12..15].copy_from_slice(&[5, 9, 14]);
        // SAFETY: a page of the test's own, never freed, longer than its code, which reads inside `class`.
        let range = unsafe {
            let page = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(all.as_ptr(), page.cast(), all.len());
            let range = std::mem::transmute::<*mut std::ffi::c_void, Range>(page);
            [(1, 9, 1), (2, 14, 1), (1, 9, 0), (0, 5, 0), (0, 5, 1)].map(|(entry, end, laid)| range(entry, class.as_ptr(), end, laid))
        };
        assert_eq!(range, [4, 5, 9, 5, 0]);
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read: the instructions are the four the
    /// stub stands in for, and no jump of the function goes between them.
    #[test]
    fn the_instructions_are_the_titles_and_whole() {
        use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, Register};
        let m = leonida_game::mips::mips(BUILD).expect("the build's table");
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let (at, len) = (m.first_range.rva, m.first_range.entry.length());
        let code = leonida_core::title_code::in_file(&file, m.add_entry, at + len + 0x400 - m.add_entry).expect("in the file");
        let all: Vec<Instruction> = Decoder::with_ip(64, code, m.add_entry as u64, DecoderOptions::NONE).iter().collect();
        let first = all.iter().position(|i| i.ip() == at as u64).expect("a whole instruction");
        let four = &all[first..first + 4];
        assert_eq!(four[3].next_ip(), (at + len) as u64);
        assert_eq!([0, 1, 2, 3].map(|i| four[i].mnemonic()), [Mnemonic::Cmp, Mnemonic::Je, Mnemonic::Lea, Mnemonic::Sub]);
        assert_eq!((four[0].memory_base(), four[0].memory_displacement64()), (Register::RSP, 0x2E));
        assert_eq!(four[1].near_branch64(), four[3].next_ip());
        assert_eq!((four[2].op0_register(), four[2].memory_base()), (Register::R8D, Register::R14));
        assert_eq!((four[3].op0_register(), four[3].memory_base()), (Register::R9W, Register::R15));
        assert_eq!((four[3].memory_index(), four[3].memory_index_scale(), four[3].memory_displacement64()), (Register::R8, 2, 0x18));
        assert!(all.iter().all(|i| i.near_branch64() <= at as u64 || i.near_branch64() >= (at + len) as u64));
    }
}
