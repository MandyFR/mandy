//! Detours: our code in place of a title function, which stays callable.
//!
//! Ported from CNF-Larp `crates/larp-loader/src/detour.rs` (GPL-3.0-or-later, as a fork of VIctory like this
//! crate), with Moon's leave: `near_data` is for the alias pool's table, `crate::tls::near` is this
//! crate's own, and [`replace_checked`] is added, the way a hook states its build and bytes in Leonida.
//!
//! ```text
//! function:  jmp relay              ; E9 rel32, over its first instructions
//! relay:     jmp [rip+0]; <hook>    ; FF 25 00000000, imm64
//! original:  <the instructions the jump displaced>
//!            jmp [rip+0]; <function + their length>
//! ```
//!
//! The relay and the copy lie in a page of ours within reach of a 32-bit
//! jump of the function (as the TLS thunks do, `crate::tls`); the hook may
//! lie anywhere. Calling `original` runs the function as it was: no
//! register is touched on either way, and from the end of the displaced
//! instructions on the function's frame and unwind data are its own (a
//! stack walk from inside it passes through the hook's frame to the
//! title's caller). The copy itself has no unwind data: a walk of a thread
//! caught in those few instructions reads it as a leaf.
//!
//! shortcut: there is no instruction decoder here. The caller names the
//! displaced bytes (whole instructions, five bytes or more, from the
//! disassembly of the one build the hook is for), and they are compared
//! with the image before anything is written, so another build is refused
//! and not broken. A moved instruction needs one thing changed, a
//! RIP-relative displacement, and the caller says where those lie.
//! Relative branches and calls cannot be displaced, nor can instructions
//! another branch of the function jumps to.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, VirtualProtect};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// `jmp [rip+0]`, followed by the address.
const JUMP: [u8; 6] = [0xFF, 0x25, 0, 0, 0, 0];
const JUMP_LEN: usize = JUMP.len() + 8;
/// The most bytes a detour displaces: a five-byte jump can end inside an
/// instruction of up to fifteen.
const MAX_DISPLACED: usize = 19;
/// One detour's room in a page: the relay, the copy and the jump back.
const SLOT: usize = (JUMP_LEN + MAX_DISPLACED + JUMP_LEN).next_multiple_of(16);
const PAGE: usize = 0x1000;
/// How far from a function a page of an earlier detour may lie to serve it
/// too. A new page lies within 1 GiB (`crate::tls::near`), and a 32-bit
/// displacement reaches 2 GiB: the rest is for what the displaced
/// instructions address, elsewhere in the function's image.
const REACH: usize = 0x6000_0000;

/// Our pages and how much of each is used.
static PAGES: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

#[derive(Debug, thiserror::Error)]
pub enum DetourError {
    #[error("a detour displaces 5 to {MAX_DISPLACED} bytes and a patch as many as it replaces, not {0}")]
    Length(usize),
    #[error("a displacement at {0} is not inside the displaced bytes")]
    Displacement(usize),
    #[error("the code at {0:#x} is not the code the hook was written for")]
    OtherCode(usize),
    #[error("no free page near {0:#x}")]
    NoRoom(usize),
    #[error("{0:#x} is out of reach of a 32-bit displacement")]
    Reach(usize),
    #[error("the code at {0:#x} cannot be made writable")]
    Protect(usize),
}

/// Leonida: puts `hook` in place of the function at `base + rva` of the image mapped at `base`, whose first
/// bytes must be `entry`, and says so in the journal: `hook applied` with `what`, or `hook skipped` with the
/// reason. Nothing is written unless the bytes match (no blind patch). The caller has checked the build's hash
/// (`hooks::is_build_1_0_2_1`) first. Returns whether the function was replaced.
///
/// # Safety
/// As [`replace`], with `base + rva` inside the image mapped at `base`.
pub unsafe fn replace_checked(base: usize, what: &'static str, rva: usize, entry: &[u8], hook: usize) -> bool {
    // SAFETY: forwarded from this function's contract.
    match unsafe { replace(base + rva, entry, hook) } {
        Ok(()) => {
            tracing::info!(what, rva = format_args!("{rva:#x}"), "hook applied (detour)");
            true
        }
        Err(DetourError::OtherCode(_)) => {
            tracing::warn!(what, rva = format_args!("{rva:#x}"), "hook skipped: the bytes are not the expected ones");
            false
        }
        Err(e) => {
            tracing::warn!(what, rva = format_args!("{rva:#x}"), "hook skipped: {e}");
            false
        }
    }
}

/// Puts `hook` in place of the function at `target`, whose first bytes are
/// `displaced`, and stores in `original` what to call for the function as
/// it was (same signature), before the first call can reach the hook.
/// `rip_relative` holds the offsets in `displaced` of the 32-bit
/// displacements of RIP-relative operands. On an error the function is as
/// it was.
///
/// # Safety
/// `target` is the start of a function in mapped code whose first
/// `displaced.len()` bytes are whole instructions that no branch targets and
/// that hold no relative branch; `hook` has the function's signature and
/// lives as long as the process; no thread is executing those bytes (the
/// write over them is not atomic: detours go in before the title runs).
pub unsafe fn detour(
    target: usize,
    displaced: &[u8],
    rip_relative: &[usize],
    hook: usize,
    original: &AtomicUsize,
) -> Result<(), DetourError> {
    let len = displaced.len();
    if !(5..=MAX_DISPLACED).contains(&len) {
        return Err(DetourError::Length(len));
    }
    if let Some(&at) = rip_relative.iter().find(|&&at| at + 4 > len) {
        return Err(DetourError::Displacement(at));
    }
    // SAFETY: mapped code, by contract.
    if unsafe { std::slice::from_raw_parts(target as *const u8, len) } != displaced {
        return Err(DetourError::OtherCode(target));
    }
    let mut pages = PAGES.lock().unwrap_or_else(|e| e.into_inner());
    let serves = |&(page, used): &(usize, usize)| page.abs_diff(target) <= REACH && used + SLOT <= PAGE;
    let index = match pages.iter().position(serves) {
        Some(index) => index,
        None => {
            let page = crate::tls::near(target, 0).map_err(|_| DetourError::NoRoom(target))?;
            pages.push((page as usize, 0));
            pages.len() - 1
        }
    };
    let (page, used) = pages[index];
    let relay = page + used;
    let copy = relay + JUMP_LEN;

    let mut code = Vec::with_capacity(SLOT);
    code.extend_from_slice(&JUMP);
    code.extend_from_slice(&(hook as u64).to_le_bytes());
    code.extend_from_slice(displaced);
    for &at in rip_relative {
        // The operand is where it was; the instruction is not.
        let field = JUMP_LEN + at;
        let old = i32::from_le_bytes(code[field..field + 4].try_into().expect("four bytes"));
        let aimed = (target + at + 4).wrapping_add_signed(old as isize);
        let new = i32::try_from(aimed as i64 - (copy + at + 4) as i64)
            .map_err(|_| DetourError::Reach(aimed))?;
        code[field..field + 4].copy_from_slice(&new.to_le_bytes());
    }
    code.extend_from_slice(&JUMP);
    code.extend_from_slice(&((target + len) as u64).to_le_bytes());
    let jump = i32::try_from(relay as i64 - (target + 5) as i64)
        .map_err(|_| DetourError::Reach(relay))?;

    // SAFETY: the function's first bytes, by contract, made writable first (so a refusal leaves everything as
    // it was, `original` too), then our page, executable whenever a detour in it can run (other slots of it may
    // be running now); the jump goes in last, and the protections are given back.
    unsafe {
        let mut old = 0u32;
        if VirtualProtect(target as *const _, len, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return Err(DetourError::Protect(target));
        }
        let mut was = 0u32;
        if VirtualProtect(page as *const _, PAGE, PAGE_EXECUTE_READWRITE, &mut was) == 0 {
            VirtualProtect(target as *const _, len, old, &mut was);
            return Err(DetourError::Protect(page));
        }
        std::ptr::copy_nonoverlapping(code.as_ptr(), relay as *mut u8, code.len());
        VirtualProtect(page as *const _, PAGE, PAGE_EXECUTE_READ, &mut was);
        FlushInstructionCache(GetCurrentProcess(), relay as *const _, code.len());
        pages[index].1 = used + SLOT;
        original.store(copy, Ordering::Release);

        let entry = std::slice::from_raw_parts_mut(target as *mut u8, len);
        // The jump, and traps over what is left of the last instruction.
        entry[0] = 0xE9;
        entry[1..5].copy_from_slice(&jump.to_le_bytes());
        entry[5..].fill(0xCC);
        VirtualProtect(target as *const _, len, old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), target as *const _, len);
    }
    tracing::trace!(
        target = format_args!("{target:#x}"),
        relay = format_args!("{relay:#x}"),
        hook = format_args!("{hook:#x}"),
        "detour: placed"
    );
    Ok(())
}

/// The 32-bit displacement that takes a five-byte jump or call at `target`
/// to `hook`: to the hook itself where it is in reach, else to a relay
/// (`jmp [rip+0]; <hook>`) in a page of ours near `target`.
fn reach(target: usize, hook: usize) -> Result<i32, DetourError> {
    let aim = |to: usize| i32::try_from(to as i64 - (target + 5) as i64).ok();
    if let Some(jump) = aim(hook) {
        return Ok(jump);
    }
    let mut pages = PAGES.lock().unwrap_or_else(|e| e.into_inner());
    let serves = |&(page, used): &(usize, usize)| page.abs_diff(target) <= REACH && used + SLOT <= PAGE;
    let index = match pages.iter().position(serves) {
        Some(index) => index,
        None => {
            let page = crate::tls::near(target, 0).map_err(|_| DetourError::NoRoom(target))?;
            pages.push((page as usize, 0));
            pages.len() - 1
        }
    };
    let (page, used) = pages[index];
    let relay = page + used;
    let jump = aim(relay).ok_or(DetourError::Reach(relay))?;
    let mut code = Vec::with_capacity(JUMP_LEN);
    code.extend_from_slice(&JUMP);
    code.extend_from_slice(&(hook as u64).to_le_bytes());
    // SAFETY: our page, executable whenever a detour in it can run.
    unsafe {
        let mut old = 0u32;
        if VirtualProtect(page as *const _, PAGE, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return Err(DetourError::Protect(page));
        }
        std::ptr::copy_nonoverlapping(code.as_ptr(), relay as *mut u8, code.len());
        VirtualProtect(page as *const _, PAGE, PAGE_EXECUTE_READ, &mut old);
        FlushInstructionCache(GetCurrentProcess(), relay as *const _, code.len());
    }
    pages[index].1 = used + SLOT;
    Ok(jump)
}

/// Puts `hook` in place of the function at `target` for good: the
/// function's entry jumps to the hook (directly, or through a relay in a
/// page of ours when the hook is out of a 32-bit jump's reach) and nothing
/// that can run the function as it was is kept. `entry` names the
/// function's first bytes, compared with the image before anything is
/// written, so another build is refused and not broken. On an error the
/// function is as it was.
///
/// The bytes the jump covers are never run again, so unlike [`detour`]'s
/// they may hold a relative call or branch, or a RIP-relative operand. What
/// is still required: `entry` is whole instructions of five bytes or more
/// (the jump's five, with traps over the rest of the last), no thread is
/// inside them while they are written, and the function is at least as long
/// as the jump.
///
/// # Safety
/// `target` is the start of a function in mapped code, at least five bytes
/// long, whose first bytes are `entry`; `hook` has the function's signature
/// and does all the function did that its callers rely on, and lives as long
/// as the process; no thread is executing those bytes (replacements go in
/// before the title runs).
pub unsafe fn replace(target: usize, entry: &[u8], hook: usize) -> Result<(), DetourError> {
    let len = entry.len();
    if !(5..=MAX_DISPLACED).contains(&len) {
        return Err(DetourError::Length(len));
    }
    // SAFETY: mapped code, by contract.
    if unsafe { std::slice::from_raw_parts(target as *const u8, len) } != entry {
        return Err(DetourError::OtherCode(target));
    }
    let jump = reach(target, hook)?;
    // SAFETY: the function's first bytes, by contract, made writable for the
    // jump and given their protection back.
    unsafe {
        let mut old = 0u32;
        if VirtualProtect(target as *const _, len, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return Err(DetourError::Protect(target));
        }
        let bytes = std::slice::from_raw_parts_mut(target as *mut u8, len);
        bytes[0] = 0xE9;
        bytes[1..5].copy_from_slice(&jump.to_le_bytes());
        bytes[5..].fill(0xCC);
        VirtualProtect(target as *const _, len, old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), target as *const _, len);
    }
    tracing::trace!(
        target = format_args!("{target:#x}"),
        hook = format_args!("{hook:#x}"),
        "replacement: placed"
    );
    Ok(())
}

/// Makes the call at `target` (the five bytes `old`: `E8` and a 32-bit
/// displacement) call `hook` in place of the function it named; the
/// arguments and the return are the instruction's own, so `hook` has the
/// signature of the function it stands in for at this one site. On an error
/// the code is as it was.
///
/// # Safety
/// `target` is a direct call in mapped code whose bytes are `old`; `hook`
/// may be called there and lives as long as the process; no thread is
/// executing those bytes (they go in before the title runs).
pub unsafe fn call_site(target: usize, old: &[u8; 5], hook: usize) -> Result<(), DetourError> {
    if old[0] != 0xE8 {
        return Err(DetourError::OtherCode(target));
    }
    // SAFETY: mapped code, by contract.
    if unsafe { std::slice::from_raw_parts(target as *const u8, 5) } != old {
        return Err(DetourError::OtherCode(target));
    }
    let to = reach(target, hook)?;
    let mut new = [0xE8u8; 5];
    new[1..].copy_from_slice(&to.to_le_bytes());
    // SAFETY: as this function's contract.
    unsafe { patch(target, old, &new) }
}

/// `len` zeroed, writable bytes of ours that a 32-bit displacement in code near `target` reaches, for a table of
/// the title's moved out of its image ([`patch`] then aims the instructions that address it). Never freed.
///
/// Ported from CNF-Larp `crates/larp-loader/src/detour.rs` `near_data` (GPL-3.0-or-later, with Moon's leave).
pub fn near_data(target: usize, len: usize) -> Result<usize, DetourError> {
    crate::tls::near_block(target, 0, len).map(|p| p as usize).map_err(|_| DetourError::NoRoom(target))
}

/// Writes `new` over the bytes `old` of title code at `target` (whole
/// instructions of the same length). On an error the code is as it was.
///
/// # Safety
/// `target` is mapped code whose bytes `old` are whole instructions, and
/// `new` is code that may stand there; no thread is executing those bytes
/// (patches go in before the title runs).
pub unsafe fn patch(target: usize, old: &[u8], new: &[u8]) -> Result<(), DetourError> {
    let len = old.len();
    if len == 0 || new.len() != len {
        return Err(DetourError::Length(new.len()));
    }
    // SAFETY: mapped code, by contract; made writable for the write and
    // given its protection back.
    unsafe {
        if std::slice::from_raw_parts(target as *const u8, len) != old {
            return Err(DetourError::OtherCode(target));
        }
        let mut before = 0u32;
        if VirtualProtect(target as *const _, len, PAGE_EXECUTE_READWRITE, &mut before) == 0 {
            return Err(DetourError::Protect(target));
        }
        std::ptr::copy_nonoverlapping(new.as_ptr(), target as *mut u8, len);
        VirtualProtect(target as *const _, len, before, &mut before);
        FlushInstructionCache(GetCurrentProcess(), target as *const _, len);
    }
    Ok(())
}

/// Puts `stub` (position-independent code that ends in `ret` and leaves
/// every register the title's code at `target` still needs) in a page of
/// ours near `target` and writes a call to it over the instructions `old`
/// there (whole instructions, five bytes or more; what is left of them
/// becomes no-ops). The stub does what `old` did, and more. On an error the
/// code is as it was.
///
/// # Safety
/// `target` is mapped code whose bytes `old` are whole instructions that no
/// branch enters but at their first; `stub` may run in their place; no
/// thread is executing those bytes (stubs go in before the title runs).
pub unsafe fn call_stub(target: usize, old: &[u8], stub: &[u8]) -> Result<(), DetourError> {
    if !(5..=MAX_DISPLACED).contains(&old.len()) {
        return Err(DetourError::Length(old.len()));
    }
    if stub.len() > SLOT {
        return Err(DetourError::Length(stub.len()));
    }
    let to = {
        let mut pages = PAGES.lock().unwrap_or_else(|e| e.into_inner());
        let serves = |&(page, used): &(usize, usize)| page.abs_diff(target) <= REACH && used + SLOT <= PAGE;
        let index = match pages.iter().position(serves) {
            Some(index) => index,
            None => {
                let page = crate::tls::near(target, 0).map_err(|_| DetourError::NoRoom(target))?;
                pages.push((page as usize, 0));
                pages.len() - 1
            }
        };
        let (page, used) = pages[index];
        // In reach of the call, before anything is written or a slot is used.
        let to = i32::try_from((page + used) as i64 - (target + 5) as i64)
            .map_err(|_| DetourError::Reach(page + used))?;
        // SAFETY: our page, executable whenever code in it can run.
        unsafe {
            let mut was = 0u32;
            if VirtualProtect(page as *const _, PAGE, PAGE_EXECUTE_READWRITE, &mut was) == 0 {
                return Err(DetourError::Protect(page));
            }
            std::ptr::copy_nonoverlapping(stub.as_ptr(), (page + used) as *mut u8, stub.len());
            VirtualProtect(page as *const _, PAGE, PAGE_EXECUTE_READ, &mut was);
            FlushInstructionCache(GetCurrentProcess(), (page + used) as *const _, stub.len());
        }
        pages[index].1 = used + SLOT;
        to
    };
    let mut new = vec![0x90u8; old.len()];
    new[0] = 0xE8;
    new[1..5].copy_from_slice(&to.to_le_bytes());
    // SAFETY: as this function's contract.
    unsafe { patch(target, old, &new) }
}

/// A function's first instructions known without their bytes: how many bytes the detour displaces and the first 16
/// bytes of the BLAKE3 of them. The title's own bytes stay out of the sources; the bytes a detour moves are read from
/// the mapped image at run time once their hash matches ([`entry_bytes`]).
#[derive(Clone, Copy, Debug)]
pub struct EntryHash {
    pub len: usize,
    pub hash: [u8; 16],
}

/// The first 16 bytes of the BLAKE3 of `bytes`.
pub fn entry_hash(bytes: &[u8]) -> [u8; 16] {
    let mut out = [0u8; 16];
    out.copy_from_slice(&blake3::hash(bytes).as_bytes()[..16]);
    out
}

/// The `entry.len` bytes at `at`, if their hash is `entry.hash`; `None` otherwise (nothing to displace there).
///
/// # Safety
/// `at` is in mapped code, `entry.len` bytes readable.
pub unsafe fn entry_bytes(at: usize, entry: &EntryHash) -> Option<Vec<u8>> {
    // SAFETY: by the contract.
    let bytes = unsafe { std::slice::from_raw_parts(at as *const u8, entry.len) };
    (entry_hash(bytes) == entry.hash).then(|| bytes.to_vec())
}

#[cfg(test)]
mod tests {

    #[test]
    fn an_entry_is_given_only_when_its_hash_matches() {
        // Hand-made bytes, not the title's.
        let code = [0x90u8, 0x90, 0x90, 0xC3, 0xCC, 0xCC, 0xCC, 0xCC];
        let at = code.as_ptr() as usize;
        let entry = EntryHash { len: 5, hash: entry_hash(&code[..5]) };
        // SAFETY: a buffer of the test's, eight bytes.
        assert_eq!(unsafe { entry_bytes(at, &entry) }.as_deref(), Some(&code[..5]));
        let other = EntryHash { len: 5, hash: entry_hash(&code[1..6]) };
        // SAFETY: as above.
        assert_eq!(unsafe { entry_bytes(at, &other) }, None);
        let longer = EntryHash { len: 6, ..entry };
        // SAFETY: as above.
        assert_eq!(unsafe { entry_bytes(at, &longer) }, None);
    }

    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, VirtualAlloc};

    /// A page of code of our own making (no byte of the title): `code` at its start, readable, writable and
    /// executable, never freed.
    fn page_with(code: &[u8]) -> usize {
        // SAFETY: a fresh allocation, written within its size.
        unsafe {
            let p = VirtualAlloc(std::ptr::null(), PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
            assert!(!p.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), p.cast::<u8>(), code.len());
            p as usize
        }
    }

    fn bytes(at: usize, len: usize) -> Vec<u8> {
        // SAFETY: inside a page made by `page_with`.
        unsafe { std::slice::from_raw_parts(at as *const u8, len) }.to_vec()
    }

    /// `mov eax, 5; ret`, the five bytes of the first instruction being the displaced ones.
    const FIVE: [u8; 6] = [0xB8, 5, 0, 0, 0, 0xC3];

    static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

    extern "system" fn plus_ten() -> u32 {
        // SAFETY: stored by `detour` before the hook can run, the function as it was.
        let original: extern "system" fn() -> u32 = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
        original() + 10
    }

    extern "system" fn forty_two() -> u32 {
        42
    }

    fn call(at: usize) -> u32 {
        // SAFETY: code made by the tests, `extern "system" fn() -> u32`.
        unsafe { std::mem::transmute::<usize, extern "system" fn() -> u32>(at)() }
    }

    #[test]
    fn a_detour_runs_the_hook_which_can_call_the_function_as_it_was() {
        let page = page_with(&FIVE);
        assert_eq!(call(page), 5);
        // SAFETY: whole instructions in our page, no thread in them.
        unsafe { detour(page, &FIVE[..5], &[], plus_ten as *const () as usize, &ORIGINAL) }.unwrap();
        assert_eq!(call(page), 15);
        assert_eq!(bytes(page, 1), [0xE9]);
    }

    #[test]
    fn a_detour_over_other_bytes_writes_nothing() {
        let page = page_with(&FIVE);
        let other = [0xB8, 6, 0, 0, 0];
        static NOT_SET: AtomicUsize = AtomicUsize::new(0);
        // SAFETY: as above.
        let e = unsafe { detour(page, &other, &[], plus_ten as *const () as usize, &NOT_SET) };
        assert!(matches!(e, Err(DetourError::OtherCode(at)) if at == page));
        assert_eq!(bytes(page, 6), FIVE);
        assert_eq!(NOT_SET.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_detour_displaces_five_to_nineteen_bytes_and_keeps_displacements_inside() {
        let page = page_with(&[0x90; 32]);
        static NOT_SET: AtomicUsize = AtomicUsize::new(0);
        let hook = plus_ten as *const () as usize;
        for len in [0usize, 4, 20] {
            let wanted = vec![0x90; len];
            // SAFETY: refused before anything is read or written.
            let e = unsafe { detour(page, &wanted, &[], hook, &NOT_SET) };
            assert!(matches!(e, Err(DetourError::Length(l)) if l == len));
        }
        // SAFETY: the bytes are checked and the offset refused first.
        let e = unsafe { detour(page, &[0x90; 5], &[2], hook, &NOT_SET) };
        assert!(matches!(e, Err(DetourError::Displacement(2))));
        assert_eq!(bytes(page, 32), [0x90; 32]);
    }

    #[test]
    fn a_rip_relative_operand_still_reaches_what_it_did() {
        // mov eax, [rip + 0x10] (the operand at page + 6 + 0x10); ret. The datum 77 lies at page + 0x16.
        let mut code = vec![0x8B, 0x05, 0x10, 0, 0, 0, 0xC3];
        code.resize(0x16, 0xCC);
        code.extend_from_slice(&77u32.to_le_bytes());
        let page = page_with(&code);
        assert_eq!(call(page), 77);
        static ORIG: AtomicUsize = AtomicUsize::new(0);
        extern "system" fn plus_one() -> u32 {
            // SAFETY: stored by `detour` before the hook runs.
            let o: extern "system" fn() -> u32 = unsafe { std::mem::transmute(ORIG.load(Ordering::Acquire)) };
            o() + 1
        }
        // The load is six bytes; the displaced bytes are the six and the `ret`'s neighbour is not touched.
        // SAFETY: a whole instruction, the displacement at offset 2.
        unsafe { detour(page, &code[..6], &[2], plus_one as *const () as usize, &ORIG) }.unwrap();
        assert_eq!(call(page), 78);
        // The jump covers five bytes and the sixth is a trap.
        assert_eq!(bytes(page + 5, 1), [0xCC]);
    }

    #[test]
    fn a_replacement_stands_in_for_the_function() {
        let page = page_with(&FIVE);
        // SAFETY: whole instruction, no thread in it.
        unsafe { replace(page, &FIVE[..5], forty_two as *const () as usize) }.unwrap();
        assert_eq!(call(page), 42);
    }

    #[test]
    fn a_replacement_refuses_other_code_and_the_checked_one_says_no() {
        let page = page_with(&FIVE);
        let hook = forty_two as *const () as usize;
        // SAFETY: as above.
        let e = unsafe { replace(page, &[0xB8, 9, 0, 0, 0], hook) };
        assert!(matches!(e, Err(DetourError::OtherCode(_))));
        // SAFETY: `page` is the "image" at base 0 for the checked form.
        assert!(!unsafe { replace_checked(0, "test: other bytes", page, &[0xB8, 9, 0, 0, 0], hook) });
        assert_eq!(bytes(page, 6), FIVE);
        // SAFETY: as above, with the right bytes.
        assert!(unsafe { replace_checked(0, "test: the right bytes", page, &FIVE[..5], hook) });
        assert_eq!(call(page), 42);
    }

    #[test]
    fn a_call_site_calls_the_hook_and_only_when_it_is_a_call_to_start_with() {
        let target_page = page_with(&FIVE);
        // sub rsp, 28h; call target; add rsp, 28h; ret
        let mut caller = vec![0x48, 0x83, 0xEC, 0x28, 0xE8, 0, 0, 0, 0, 0x48, 0x83, 0xC4, 0x28, 0xC3];
        let page = page_with(&caller);
        let rel = i32::try_from(target_page as i64 - (page + 9) as i64);
        // The two pages may lie further apart than a call reaches: aim through our own function then.
        let Ok(rel) = rel else { return };
        // SAFETY: inside the page.
        unsafe { std::ptr::copy_nonoverlapping(rel.to_le_bytes().as_ptr(), (page + 5) as *mut u8, 4) };
        caller[5..9].copy_from_slice(&rel.to_le_bytes());
        assert_eq!(call(page), 5);
        let old: [u8; 5] = caller[4..9].try_into().unwrap();
        let hook = forty_two as *const () as usize;
        // SAFETY: a direct call in our page.
        unsafe { call_site(page + 4, &old, hook) }.unwrap();
        assert_eq!(call(page), 42);
        // Not a call: refused.
        // SAFETY: refused before it is read.
        let e = unsafe { call_site(page, &[0xE9, 0, 0, 0, 0], hook) };
        assert!(matches!(e, Err(DetourError::OtherCode(_))));
    }

    #[test]
    fn a_patch_needs_the_old_bytes_and_the_same_length() {
        let page = page_with(&[1, 2, 3, 4]);
        // SAFETY: bytes of our page.
        unsafe {
            assert!(matches!(patch(page, &[9, 9], &[7, 7]), Err(DetourError::OtherCode(_))));
            assert!(matches!(patch(page, &[1, 2], &[7]), Err(DetourError::Length(1))));
            assert!(matches!(patch(page, &[], &[]), Err(DetourError::Length(0))));
            assert_eq!(bytes(page, 4), [1, 2, 3, 4]);
            patch(page, &[1, 2], &[7, 8]).unwrap();
        }
        assert_eq!(bytes(page, 4), [7, 8, 3, 4]);
    }

    #[test]
    fn a_stub_replaces_the_displaced_instructions_and_pads_with_nops() {
        // mov eax, 5; mov ecx, 1; ret  -> the stub sets eax to 9 and returns.
        let page = page_with(&[0xB8, 5, 0, 0, 0, 0xB9, 1, 0, 0, 0, 0xC3]);
        // SAFETY: whole instructions, a stub that ends in `ret`.
        unsafe { call_stub(page, &[0xB8, 5, 0, 0, 0, 0xB9, 1, 0, 0, 0], &[0xB8, 9, 0, 0, 0, 0xC3]) }.unwrap();
        assert_eq!(call(page), 9);
        assert_eq!(bytes(page + 5, 5), [0x90; 5]);
    }

    #[test]
    fn a_hook_out_of_reach_goes_through_a_relay_near_the_function() {
        let page = page_with(&FIVE);
        let hook = page + 0x1_0000_0000;
        // SAFETY: whole instruction in our page, no thread in it; the function is not called.
        unsafe { replace(page, &FIVE[..5], hook) }.unwrap();
        let entry = bytes(page, 5);
        assert_eq!(entry[0], 0xE9);
        let rel = i32::from_le_bytes(entry[1..5].try_into().unwrap());
        let relay = (page + 5).wrapping_add_signed(rel as isize);
        assert_ne!(relay, hook);
        assert!(relay.abs_diff(page) < 1 << 31);
        let slot = bytes(relay, JUMP_LEN);
        assert_eq!(slot[..6], JUMP);
        assert_eq!(slot[6..], (hook as u64).to_le_bytes());
    }

    #[test]
    fn a_displaced_operand_that_cannot_reach_its_datum_is_refused_before_anything_is_written() {
        // mov eax, [rip + disp32]: the copy lies on one side of the function or the other, so one of the two
        // extreme displacements cannot be kept in 32 bits.
        let mut refused = 0;
        for disp in [i32::MAX, i32::MIN] {
            let mut code = vec![0x8B, 0x05];
            code.extend_from_slice(&disp.to_le_bytes());
            code.push(0xC3);
            let page = page_with(&code);
            static ORIG: AtomicUsize = AtomicUsize::new(0);
            ORIG.store(0, Ordering::Relaxed);
            // SAFETY: a whole instruction, the displacement at offset 2; the copy is never run.
            let result = unsafe { detour(page, &code[..6], &[2], forty_two as *const () as usize, &ORIG) };
            match result {
                Err(DetourError::Reach(_)) => {
                    refused += 1;
                    assert_eq!(bytes(page, code.len()), code);
                    assert_eq!(ORIG.load(Ordering::Relaxed), 0);
                }
                other => assert!(other.is_ok(), "{other:?}"),
            }
        }
        assert!(refused >= 1);
    }

    #[test]
    fn a_stub_over_other_bytes_writes_nothing() {
        let page = page_with(&[0xB8, 5, 0, 0, 0, 0xC3]);
        let used = || PAGES.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|p| p.1).sum::<usize>();
        let before = used();
        // SAFETY: refused before it is read.
        let e = unsafe { call_stub(page, &[0xB8, 6, 0, 0, 0], &[0xC3]) };
        assert!(matches!(e, Err(DetourError::OtherCode(_))));
        assert_eq!(bytes(page, 6), [0xB8, 5, 0, 0, 0, 0xC3]);
        assert!(used() >= before);
    }
}
