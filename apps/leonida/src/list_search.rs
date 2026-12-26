//! A search that ends where there is nothing to find (`leonida_game::hooks::ListSearch`, `LEONIDA_LIST_SEARCH`).
//!
//! The title keeps what a frame draws in a table it looks things up in by their number: groups of 16 places, one after
//! the other from the one the number names, until the number is met. A group with a place never used is the end: had the
//! number been put in, it would be there. Every search of this table looks for that but one, which goes on to the next
//! group, and the next, without end. It is met when the thing was taken away, or its number given to another, between
//! the frame that drew it and the work left over from that frame: a teleport, a loading, a slow frame. The thread never
//! comes back, the next frame waits for it, and the title ends itself 30 s later.
//!
//! The one jump with which that search goes on to the next group now goes by here: with a place never used in the group
//! just looked at, the search leaves by its own way out, as for a thing it does not draw. A search that finds what it
//! looks for in its first group never comes here.
//!
//! On by default: it only ends a search that has no end. `LEONIDA_LIST_SEARCH=0` (or `off`) leaves the title's code.
//! Nothing is placed unless the code the table names is there, whole.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use leonida_game::hooks::ListSearch;

/// Where the search looks at a group, and where it leaves.
static LOOK: AtomicUsize = AtomicUsize::new(0);
static LEAVE: AtomicUsize = AtomicUsize::new(0);
/// Searches ended here.
static ENDED: AtomicU64 = AtomicU64::new(0);

/// In place of the jump back to the look, as the title has it there: the next group's number in `eax` (the one looked at
/// is the one before), the groups at `rdx`, each of 144 bytes, its first 16 the marks of its places. A mark of 80h is a
/// place never used. `rbx`, `r11`, `xmm1` and the flags are made anew by the look, and the way out has no use for them.
#[unsafe(naked)]
unsafe extern "system" fn next_group() {
    core::arch::naked_asm!(
        "lea ebx, [rax - 1]",
        "lea rbx, [rbx + rbx*8]",
        "shl rbx, 4",
        "vmovdqu xmm1, xmmword ptr [rdx + rbx]",
        "vpsignb xmm1, xmm1, xmm1", // (80h alone stays below 0)
        "vpmovmskb r11d, xmm1",
        "test r11d, r11d",
        "jnz 2f",
        "jmp qword ptr [rip + {look}]",
        "2:",
        "lock inc qword ptr [rip + {ended}]",
        "jmp qword ptr [rip + {leave}]",
        look = sym LOOK,
        leave = sym LEAVE,
        ended = sym ENDED,
    )
}

/// What there is to say since the last time: the first, then each doubling. For the one thread that asks now and then.
pub fn notice() -> Option<String> {
    static SAID: AtomicU64 = AtomicU64::new(0);
    let (said, n) = (SAID.load(Ordering::Relaxed), ENDED.load(Ordering::Relaxed));
    if n == said || n < 2 * said {
        return None;
    }
    SAID.store(n, Ordering::Relaxed);
    Some(format!(
        "list search: the title looked for something it no longer draws, which it does without end; {n} searches ended \
         (LEONIDA_LIST_SEARCH)"
    ))
}

/// Puts [`next_group`] in place of the jump.
///
/// # Safety
/// `base` is where the image the table is for is mapped, and no title code runs yet.
unsafe fn place(table: &ListSearch, base: usize) -> Result<(), String> {
    // SAFETY: mapped code of this image, read before anything is written.
    if unsafe { table.whole.entry.read(base + table.whole.rva) }.is_none() {
        return Err("the title's code is not the one the table names".into());
    }
    LOOK.store(base + table.look, Ordering::Relaxed);
    LEAVE.store(base + table.leave, Ordering::Relaxed);
    // SAFETY: a jump of this exact image (its function compared whole), and what stands in for it goes on where it went or
    // by the function's own way out, with all that either has use for as it was; no title code runs yet.
    unsafe { leonida_loader::jump_site(base + table.next, &table.jump(), next_group as *const () as usize) }
        .map_err(|e| e.to_string())
}

/// Has the search end in the image at `base` if there is a table for its build and the switch has not turned it off.
/// Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_LIST_SEARCH") {
        tracing::info!("list search: off (LEONIDA_LIST_SEARCH)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.list_search) else {
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(&table, base) } {
        Ok(()) => tracing::info!("hook: a search for what a frame no longer draws comes to an end (LEONIDA_LIST_SEARCH)"),
        Err(e) => tracing::warn!("list search: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    fn table() -> ListSearch {
        leonida_game::hooks::hooks(BUILD).and_then(|h| h.list_search).expect("the build's entry")
    }

    /// A group of the title's: 16 marks, then 16 numbers with what goes with each.
    #[repr(C, align(16))]
    #[derive(Clone, Copy)]
    struct Group([u8; 16], [u64; 16]);

    /// Calls `code` as the title's search stands at its jump: the next group's number in `eax`, the groups in `rdx`.
    /// Every register but the four the look makes anew is asked to be as it was. `code` ends in a `ret` of the test's.
    #[cfg(windows)]
    fn from_the_jump(code: usize, next: u32, groups: &[Group]) -> u32 {
        let (group, kept): (u32, u64);
        // SAFETY: the test's own code, which reads the groups and returns; what it changes is named.
        unsafe {
            std::arch::asm!(
                "push rbx",
                "call {code}",
                "pop rbx",
                code = in(reg) code,
                inout("eax") next => group,
                inout("r8") 0x1234_5678_u64 => kept,
                in("rdx") groups.as_ptr(),
                out("r11") _,
                out("xmm1") _,
            );
        }
        assert_eq!(kept, 0x1234_5678);
        group
    }

    /// One code for both ways, so in one test: a full group goes on to the next, one with a place never used is the end,
    /// and one whose places were used and given back (FEh) is not.
    #[test]
    #[cfg(windows)]
    fn a_group_with_a_place_never_used_is_the_end() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        // SAFETY: a page of the test's own (kept): the two ways on, told apart in `eax`'s top bit.
        let page = unsafe {
            let page = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as *mut u8;
            assert!(!page.is_null());
            let look = [0xC3u8]; // ret
            let leave = [0x0D, 0, 0, 0, 0x80, 0xC3]; // or eax, 80000000h; ret
            std::ptr::copy_nonoverlapping(look.as_ptr(), page, look.len());
            std::ptr::copy_nonoverlapping(leave.as_ptr(), page.add(0x10), leave.len());
            page as usize
        };
        LOOK.store(page, Ordering::Relaxed);
        LEAVE.store(page + 0x10, Ordering::Relaxed);
        let full = Group([0x11; 16], [0; 16]);
        let mut given_back = full;
        given_back.0[3] = 0xFE;
        let mut ends = full;
        ends.0[15] = 0x80;
        let groups = [full, given_back, ends, full];
        let code = next_group as *const () as usize;
        assert_eq!(from_the_jump(code, 1, &groups), 1, "on to the next group");
        assert_eq!(from_the_jump(code, 2, &groups), 2, "on, past places given back");
        assert_eq!(from_the_jump(code, 3, &groups), 3 | 1 << 31, "the end");
        assert_eq!(from_the_jump(code, 4, &groups), 4);
        assert_eq!(ENDED.load(Ordering::Relaxed), 1);
        assert!(notice().is_some_and(|said| said.contains("1 searches ended")));
        assert_eq!(notice(), None);
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read: the jump is the one to the
    /// look, after `inc eax`, and the way out ends the function.
    #[test]
    fn the_jump_is_the_search_s_way_to_the_next_group() {
        use iced_x86::{Decoder, DecoderOptions, Mnemonic};
        let t = table();
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let whole = leonida_core::title_code::in_file(&file, t.whole.rva, t.whole.entry.length()).expect("in the file");
        assert!(t.whole.entry.is(whole));
        let mut decoder = Decoder::with_ip(64, whole, t.whole.rva as u64, DecoderOptions::NONE);
        let code: Vec<_> = decoder.iter().collect();
        let at = |rva: usize| code.iter().position(|i| i.ip() == rva as u64).expect("a whole instruction");
        let jump = at(t.next);
        assert_eq!(code[jump].near_branch64(), t.look as u64);
        assert_eq!(whole[t.next - t.whole.rva..][..5], t.jump());
        assert_eq!(code[jump - 1].mnemonic(), Mnemonic::Inc);
        let to_it = code.iter().filter(|i| i.near_branch64() == t.next as u64).count();
        assert_eq!(to_it, 0, "nobody jumps past the `inc`");
        let out = &code[at(t.leave)..][..10];
        assert_eq!(out[0].mnemonic(), Mnemonic::Add);
        assert!(out[1..9].iter().all(|i| i.mnemonic() == Mnemonic::Pop));
        assert_eq!(out[9].mnemonic(), Mnemonic::Ret);
    }
}
