//! A child entity that is gone is left out instead of being called
//! (`leonida_game::hooks::ChildGuard`, `LEONIDA_CHILD_GUARD`).
//!
//! One of the title's entities is made of others: it keeps an array of
//! pointers to its children, hands its state on to each with a virtual call,
//! and later asks each child what it is. A child can be destroyed while the
//! array still names it. On the console its freed memory keeps what it held,
//! so the calls go through; here that memory may have been given back or
//! cleared, the child's first eight bytes (its table of virtual functions)
//! read zero, and the title dies with `0xc0000005` reading address 0x28.
//!
//! Both loops now look at those eight bytes first. A child that has none is
//! passed over: the first loop goes on to its own test, past the copy of the
//! state into the child, and the second to the next child. Nothing is called
//! on it, nothing written to it. Every other child gets exactly the call it
//! had.
//!
//! On by default: it only replaces a crash. `LEONIDA_CHILD_GUARD=0` (or
//! `off`) leaves the title's code. Nothing is placed unless the code the
//! table names is there.

use std::sync::atomic::{AtomicU64, Ordering};

use leonida_game::hooks::ChildGuard;

/// Children passed over.
static PASSED_OVER: AtomicU64 = AtomicU64::new(0);

/// Called by a stub for a child that is gone.
extern "system" fn passed_over() {
    let n = PASSED_OVER.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_power_of_two() {
        tracing::warn!(
            "child guard: a child entity that no longer exists was passed over instead of being called; {n} so far \
             (LEONIDA_CHILD_GUARD)"
        );
    }
}

/// The end of both stubs: tells [`passed_over`], then returns `past` bytes
/// after where the call that led here would have returned. The stubs stand
/// where the title makes calls or is about to, so no volatile register is
/// read again where they return to, and the stack is 16-byte aligned plus
/// the return address.
fn pass_over(code: &mut Vec<u8>, tell: usize, past: u8) {
    code.extend([0x48, 0x83, 0xEC, 0x28]); // sub rsp, 28h (shadow space, alignment)
    code.extend([0x48, 0xB8]); // mov rax, tell
    code.extend((tell as u64).to_le_bytes());
    code.extend([0xFF, 0xD0]); // call rax
    code.extend([0x48, 0x83, 0xC4, 0x28]); // add rsp, 28h
    code.extend([0x48, 0x83, 0x04, 0x24, past]); // add qword [rsp], past
    code.push(0xC3); // ret
}

/// In place of the first loop's load of the child's table (child in r15) and
/// its call of the function at `slot` in it: the same, unless the table is
/// null. The function is jumped to, so it returns where the call would have.
fn hand_on_stub(tell: usize, slot: u8, past: u8) -> Vec<u8> {
    let mut code = Vec::with_capacity(48);
    code.extend([0x49, 0x8B, 0x07]); // mov rax, [r15]
    code.extend([0x48, 0x85, 0xC0]); // test rax, rax
    code.extend([0x74, 0x03]); // jz .gone
    code.extend([0xFF, 0x60, slot]); // jmp [rax + slot]
    pass_over(&mut code, tell, past); // .gone:
    code
}

/// In place of `first`, the instruction the second loop starts its questions
/// to a child (in rdi) with: the same, unless the child's table is null.
/// The instruction must not read or need the flags.
fn ask_stub(tell: usize, first: &[u8], past: u8) -> Vec<u8> {
    let mut code = Vec::with_capacity(48);
    code.extend([0x48, 0x83, 0x3F, 0x00]); // cmp qword [rdi], 0
    code.extend([0x74, first.len() as u8 + 1]); // je .gone
    code.extend(first);
    code.push(0xC3); // ret
    pass_over(&mut code, tell, past); // .gone:
    code
}

/// How far past the return of a five-byte call at `site` the code at `next`
/// is; `None` if that is not a short way forward.
fn past(site: usize, next: usize) -> Option<u8> {
    u8::try_from(next.checked_sub(site + 5)?).ok().filter(|&d| d < 0x80)
}

/// Places both stubs, or neither if either place is not the code the table
/// names.
///
/// # Safety
/// `base` is where the image the table is for is mapped, and no title code
/// runs yet.
unsafe fn place(table: &ChildGuard, base: usize) -> Result<(), String> {
    let tell = passed_over as *const () as usize;
    let (hand_on, ask) = (&table.hand_on, &table.ask);
    let far = |f: &leonida_game::hooks::Function, next| past(f.rva, next).ok_or("the table's places do not hold together");
    let (hand_past, ask_past) = (far(hand_on, table.hand_on_next)?, far(ask, table.ask_next)?);
    // SAFETY: mapped code of this image, read before anything is written.
    let (there, first) = unsafe { (hand_on.entry.read(base + hand_on.rva), ask.entry.read(base + ask.rva)) };
    let (Some(_), Some(first)) = (there, first) else {
        return Err("the title's code is not the one the table names".into());
    };
    let stub = hand_on_stub(tell, table.slot, hand_past);
    // SAFETY: whole instructions of this exact image (compared), entered only at the first; the stub
    // does what they did and more; no title code runs yet.
    unsafe { leonida_loader::call_stub(base + hand_on.rva, &hand_on.entry, &stub) }.map_err(|e| e.to_string())?;
    let stub = ask_stub(tell, &first, ask_past);
    // SAFETY: as above.
    unsafe { leonida_loader::call_stub(base + ask.rva, &ask.entry, &stub) }
        .map_err(|e| format!("the questions not guarded: {e}"))
}

/// Guards both loops of the image at `base` if there is a table for its
/// build and the switch has not turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_CHILD_GUARD") {
        tracing::info!("child guard: off (LEONIDA_CHILD_GUARD)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.child_guard) else {
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(&table, base) } {
        Ok(()) => tracing::info!("hook: a child entity that no longer exists is passed over (LEONIDA_CHILD_GUARD)"),
        Err(e) => tracing::warn!("child guard: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic};

    const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    fn table() -> ChildGuard {
        leonida_game::hooks::hooks(BUILD).and_then(|h| h.child_guard).expect("the build's entry")
    }

    fn decode(bytes: &[u8]) -> Vec<Instruction> {
        let mut d = Decoder::with_ip(64, bytes, 0, DecoderOptions::NONE);
        let mut out = Vec::new();
        while d.can_decode() {
            out.push(d.decode());
        }
        out
    }

    #[test]
    fn the_branches_of_both_stubs_land_on_the_way_past() {
        for stub in [hand_on_stub(0x1234, 0x28, 0x2C), ask_stub(0x1234, &[0xBA, 1, 2, 3, 4], 0x3A)] {
            // What a slot of `leonida_loader::call_stub` holds.
            assert!(stub.len() <= 48, "{}", stub.len());
            let code = decode(&stub);
            let branch = code.iter().find(|i| i.mnemonic() == Mnemonic::Je).expect("a branch");
            let to = code.iter().find(|i| i.ip() == branch.near_branch64()).expect("a whole instruction");
            assert_eq!(to.mnemonic(), Mnemonic::Sub);
            assert_eq!(code.last().map(Instruction::mnemonic), Some(Mnemonic::Ret));
        }
    }

    #[test]
    fn the_places_go_on_a_short_way_forward() {
        let t = table();
        assert!(t.hand_on.entry.length() >= 5 && t.ask.entry.length() >= 5);
        assert!(past(t.hand_on.rva, t.hand_on_next).is_some_and(|d| usize::from(d) >= t.hand_on.entry.length() - 5));
        assert!(past(t.ask.rva, t.ask_next).is_some_and(|d| usize::from(d) >= t.ask.entry.length() - 5));
        assert!(t.hand_on_next < t.ask.rva, "one loop, then the other");
        assert_eq!(past(0x100, 0x104), None);
        assert_eq!(past(0x100, 0x200), None);
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read, and no
    /// byte of it is said: each place is what the stubs do in its stead, and each goes on at a
    /// whole instruction.
    #[test]
    fn the_places_are_what_the_stubs_stand_for() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let t = table();
        let there = |rva: usize, len: usize| leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
        let names = |code: &[Instruction]| code.iter().map(Instruction::mnemonic).collect::<Vec<_>>();
        let hand_on = decode(there(t.hand_on.rva, t.hand_on.entry.length()));
        assert_eq!(names(&hand_on), [Mnemonic::Mov, Mnemonic::Call]);
        assert_eq!(hand_on[0].memory_base(), iced_x86::Register::R15);
        assert_eq!(hand_on[1].memory_displacement64(), u64::from(t.slot));
        let ask = decode(there(t.ask.rva, t.ask.entry.length()));
        assert_eq!(names(&ask), [Mnemonic::Mov]);
        for (from, to) in [(t.hand_on.rva, t.hand_on_next), (t.ask.rva, t.ask_next)] {
            let code = decode(there(from, to - from + 16));
            assert!(code.iter().any(|i| i.ip() == (to - from) as u64), "title+{to:#x} begins an instruction");
        }
    }

    #[cfg(windows)]
    mod run {
        use super::*;
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };

        /// What the fixture stands in for a site: six no-ops.
        const SITE: [u8; 6] = [0x90; 6];
        /// Where the site is in the fixture, and where a child passed over goes on.
        const AT: usize = 0x20;
        const NEXT: usize = 0x40;

        /// `f(child) -> number`: the child in r15 and rdi as the loops have it, the site, then
        /// 0x100 and the site's result, or 7 for a child passed over. The result is in eax (a
        /// call's) or in edx (`in_edx`: what a question starts with).
        fn fixture(in_edx: bool) -> Vec<u8> {
            let mut code = vec![0x90u8; 0x60];
            // push r15; push rdi; sub rsp, 28h; mov r15, rcx; mov rdi, rcx; xor eax, eax; xor edx, edx
            let head = [
                0x41, 0x57, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x49, 0x89, 0xCF, 0x48, 0x89, 0xCF, 0x31, 0xC0, 0x31, 0xD2,
            ];
            code[..head.len()].copy_from_slice(&head);
            code[AT..AT + SITE.len()].copy_from_slice(&SITE);
            // mov eax, edx (or no-ops); add eax, 100h; jmp .out
            let result = if in_edx { [0x89, 0xD0] } else { [0x90; 2] };
            let after = [result[0], result[1], 0x05, 0x00, 0x01, 0x00, 0x00, 0xEB, 0x00];
            let from = AT + SITE.len();
            code[from..from + after.len()].copy_from_slice(&after);
            let out = NEXT + 5;
            code[from + after.len() - 1] = (out - from - after.len()) as u8;
            // .next: mov eax, 7
            code[NEXT..out].copy_from_slice(&[0xB8, 0x07, 0x00, 0x00, 0x00]);
            // .out: add rsp, 28h; pop rdi; pop r15; ret
            code[out..out + 8].copy_from_slice(&[0x48, 0x83, 0xC4, 0x28, 0x5F, 0x41, 0x5F, 0xC3]);
            code
        }

        extern "system" fn forty_two(_: usize) -> usize {
            42
        }

        /// Runs the fixture with `stub` at its site, on a child whose table is `table`.
        fn run(stub: &[u8], old: &[u8], in_edx: bool, table: usize) -> usize {
            let mut code = fixture(in_edx);
            code[AT..AT + old.len()].copy_from_slice(old);
            // SAFETY: a page of our own, made executable, freed below; the fixture follows the ABI.
            unsafe {
                let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
                assert!(!page.is_null());
                std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast(), code.len());
                leonida_loader::call_stub(page as usize + AT, old, stub).expect("the site holds what is expected");
                let f: extern "system" fn(*const usize) -> u32 = std::mem::transmute(page);
                let child = [table];
                let got = f(child.as_ptr()) as usize;
                VirtualFree(page, 0, MEM_RELEASE);
                got
            }
        }

        #[test]
        fn a_child_with_a_table_is_called_and_one_without_is_passed_over() {
            let functions = [0usize, 0, 0, 0, 0, forty_two as *const () as usize];
            let far = past(AT, NEXT).unwrap();
            let stub = hand_on_stub(passed_over as *const () as usize, 0x28, far);
            let before = PASSED_OVER.load(Ordering::Relaxed);
            assert_eq!(run(&stub, &SITE, false, functions.as_ptr() as usize), 0x100 + 42);
            assert_eq!(run(&stub, &SITE, false, 0), 7);
            assert!(PASSED_OVER.load(Ordering::Relaxed) > before);
        }

        #[test]
        fn the_questions_begin_as_before_for_a_child_with_a_table() {
            // mov edx, 9 (what the site starts with stays what it does)
            let first = [0xBA, 0x09, 0x00, 0x00, 0x00];
            let stub = ask_stub(passed_over as *const () as usize, &first, past(AT, NEXT).unwrap());
            assert_eq!(run(&stub, &first, true, 0x1000), 0x100 + 9);
            assert_eq!(run(&stub, &first, true, 0), 7);
        }
    }
}
