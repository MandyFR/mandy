//! The world is cleared after the people of a frame are placed in it, not meanwhile (`leonida_game::hooks::WorldClear`,
//! `LEONIDA_WORLD_CLEAR`).
//!
//! The title makes the steps of a frame's simulation into a graph once: each step names those it waits for. One places
//! people in the world, one clears the world where a teleport or a script asked for that, and two later ones wait for both.
//! But neither of the two waits for the other, so they run at once on two threads. The clearing then gives back entries of
//! a pool that the other is filling, and meets some that are half made. [`crate::late_mark`] keeps it from the half-made ones;
//! this keeps the two apart.
//!
//! The clearing now waits for the placing: the graph gets that one line more as it is made, by the title's own function.
//! It goes where the title, with the clearing's step just made and on top of its stack, asks for the step on top; the
//! placing's step lies in the frame of the function that makes the graph.
//!
//! On by default: both steps run in every frame as they did, in the order the later ones take them to have. `LEONIDA_WORLD_CLEAR=0`
//! (or `off`) leaves the title's graph. Nothing is placed unless all the code the table names is there.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use leonida_game::hooks::WorldClear;

/// Bytes between the frame of the function that makes the graph and the stub's: its return address, and room for a call.
const DEEPER: u32 = 8 + 0x28;

/// What stands for the call of `current`, "the step on top": `waits_for(the step at [frame + kept], 1)` for that step first.
fn stub(kept: u32, waits_for: usize, current: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0x83, 0xEC, 0x28]; // sub rsp, 28h
    code.extend([0x48, 0x8B, 0x8C, 0x24]); // mov rcx, [rsp + kept + DEEPER]
    code.extend((kept + DEEPER).to_le_bytes());
    code.extend([0xBA, 1, 0, 0, 0]); // mov edx, 1
    for of in [waits_for, current] {
        code.extend([0x48, 0xB8]); // mov rax, of
        code.extend((of as u64).to_le_bytes());
        code.extend([0xFF, 0xD0]); // call rax
    }
    code.extend([0x48, 0x83, 0xC4, 0x28, 0xC3]); // add rsp, 28h; ret (the answer is that of the last call)
    code
}

/// # Safety
/// `base` is where the image the table is for is mapped, and no title code runs yet.
unsafe fn place(table: &WorldClear, base: usize) -> Result<(), String> {
    for f in [&table.placing, &table.clearing, &table.waits_for, &table.current] {
        // SAFETY: the caller's; mapped code of this image.
        if unsafe { f.entry.read(base + f.rva) }.is_none() {
            return Err(format!("the title's code at +{:#x} is not the one the table names", f.rva));
        }
    }
    let stub = stub(table.kept, base + table.waits_for.rva, base + table.current.rva);
    // SAFETY: a direct call of this exact image, compared first; what stands for it does the same after a call of the title's
    // that the same function makes in the same way elsewhere; both leave the registers a call must leave.
    unsafe { leonida_loader::call_stub(base + table.asks.rva, &table.asks.bytes(), &stub) }.map_err(|e| e.to_string())
}

/// Puts the line in the graph of the image at `base` if there is a table for its build and the switch has not turned it
/// off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_WORLD_CLEAR") {
        tracing::info!("world clear: at any time, as the title has it (LEONIDA_WORLD_CLEAR=0)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.world_clear) else {
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(&table, base) } {
        Ok(()) => tracing::info!("hook: the world is cleared after people are placed in it, not meanwhile (LEONIDA_WORLD_CLEAR)"),
        Err(e) => tracing::warn!("world clear: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stub, called as the title calls: the step kept in the caller's frame is named first, then the step on top is asked for.
    #[test]
    #[cfg(windows)]
    fn the_kept_step_is_waited_for_and_the_answer_is_the_step_on_top() {
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        static NAMED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
        extern "system" fn waits_for(step: u64, how: u32) {
            NAMED[0].store(step, Relaxed);
            NAMED[1].store(u64::from(how), Relaxed);
        }
        extern "system" fn current() -> u64 {
            assert_eq!(NAMED[0].load(Relaxed), 0x1234, "asked for behind it");
            0x5678
        }
        const KEPT: u32 = 0x50;
        let code = stub(KEPT, waits_for as *const () as usize, current as *const () as usize);
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};
        // SAFETY: a page of our own, freed below.
        let page = unsafe { VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) };
        assert!(!page.is_null());
        // SAFETY: as above, and it is larger than the stub.
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast(), code.len()) };
        let answer: u64;
        // SAFETY: the stub, with a frame of ours that has the step where the title's has it; aligned as a caller's is.
        unsafe {
            std::arch::asm!(
                "push rbx",
                "mov rbx, rsp",
                "sub rsp, 0x80",
                "and rsp, -16",
                "mov qword ptr [rsp + 0x50], 0x1234",
                "call r11",
                "mov rsp, rbx",
                "pop rbx",
                in("r11") page,
                out("rax") answer,
                clobber_abi("system"),
            );
            VirtualFree(page, 0, MEM_RELEASE);
        }
        assert_eq!((answer, NAMED[1].load(Relaxed)), (0x5678, 1));
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read: the placing's step is put in the
    /// frame, and nothing changes that place or the stack until the clearing's step is made and asked for.
    #[test]
    fn the_placings_step_is_still_in_the_frame() {
        use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};
        let t = leonida_game::hooks::hooks(crate::hooks::RETAIL_BUILD).and_then(|h| h.world_clear).expect("the build's entry");
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let bytes = |rva, len| leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
        for f in [&t.placing, &t.clearing, &t.waits_for, &t.current] {
            assert!(f.entry.is(bytes(f.rva, f.entry.length())), "+{:#x}", f.rva);
        }
        assert_eq!(bytes(t.asks.rva, 5), t.asks.bytes());
        assert_eq!(t.asks.target, t.current.rva);
        assert!((t.clearing.rva..t.clearing.rva + t.clearing.entry.length()).contains(&t.asks.rva));
        let between: Vec<Instruction> =
            Decoder::with_ip(64, bytes(t.placing.rva, t.asks.rva - t.placing.rva), t.placing.rva as u64, DecoderOptions::NONE).iter().collect();
        let in_frame = |i: &Instruction| i.op0_kind() == OpKind::Memory && i.memory_base() == Register::RSP && i.memory_displacement64() == u64::from(t.kept);
        assert_eq!(between[0].mnemonic(), Mnemonic::Mov);
        assert!(in_frame(&between[0]));
        for i in &between[1..] {
            assert!(!(in_frame(i) && i.mnemonic() != Mnemonic::Cmp), "+{:#x} writes there", i.ip());
            assert!(!(i.op_count() > 0 && i.op0_kind() == OpKind::Register && i.op0_register() == Register::RSP), "+{:#x} moves the stack", i.ip());
            assert!(!matches!(i.mnemonic(), Mnemonic::Push | Mnemonic::Pop | Mnemonic::Ret | Mnemonic::INVALID), "+{:#x}", i.ip());
        }
        assert_eq!(between.last().expect("some").next_ip(), t.asks.rva as u64);
    }
}
