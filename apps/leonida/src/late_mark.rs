//! An entry of one of the title's pools counts as there once it is made, not before (`leonida_game::hooks::LateMark`,
//! `LEONIDA_LATE_MARK`).
//!
//! The pool keeps a word for each place: the next free place, or a mark that says the place is taken. To make an entry
//! the title takes a free place, marks it, then has its memory committed, makes the entry in it and stores the
//! addresses the entry goes by. Another thread that clears the world walks the pool by the marks, meets the entry in
//! between, and writes through an address that is not stored yet: `0xc0000005`, writing to address 0 or to what the
//! memory held before. Clearing the world while people are placed in it is what a teleport does.
//!
//! The mark is now set by the last step instead, with an instruction that lets nothing before it come after. Nobody
//! else can take the place meanwhile, as it has left the list of free ones, and nothing between the two asks for it.
//!
//! On by default: it only closes that gap. `LEONIDA_LATE_MARK=0` (or `off`) leaves the title's code. Nothing is placed
//! unless the code the table names is there, whole.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use leonida_game::hooks::LateMark;

/// Where the title keeps the pool's address.
static POOL: AtomicUsize = AtomicUsize::new(0);

/// Offsets in the pool: the places' words, and the mark.
const WORDS_AT: usize = 0x28;
const MARK_AT: usize = 0x30;

/// Marks place `number` of `pool` as taken.
///
/// # Safety
/// `pool` is a pool of the title's with a place of that number.
unsafe fn mark(pool: *const u8, number: usize) {
    // SAFETY: by the contract; the title reads and changes the words with atomic instructions too.
    unsafe {
        let words = pool.add(WORDS_AT).cast::<*mut u32>().read();
        let taken = pool.add(MARK_AT).cast::<u32>().read();
        AtomicU32::from_ptr(words.add(number)).fetch_or(taken, Ordering::AcqRel);
    }
}

/// In place of the last step, a store of the entry's number in the entry: the same, then the mark.
///
/// # Safety
/// Called by the title only, at the end of the making of an entry, with what it gives the function this stands for.
unsafe extern "system" fn number_stored(at: *mut u64, number: u64) {
    let pool = POOL.load(Ordering::Relaxed) as *const *const u8;
    // SAFETY: by the contract; the title has the pool while it makes an entry of it.
    unsafe {
        at.write(number);
        mark(pool.read(), number as usize);
    }
}

/// Moves the mark, or changes nothing.
///
/// # Safety
/// `base` is where the image the table is for is mapped, and no title code runs yet.
unsafe fn place(table: &LateMark, base: usize) -> Result<(), String> {
    // SAFETY: mapped code of this image, read before anything is written.
    let there = unsafe { (table.whole.entry.read(base + table.whole.rva), table.mark.entry.read(base + table.mark.rva)) };
    let (Some(_), Some(mark)) = there else {
        return Err("the title's code is not the one the table names".into());
    };
    POOL.store(base + table.pool, Ordering::Relaxed);
    let (last, call) = (base + table.last.rva, table.last.bytes());
    // SAFETY: a direct call of this exact image (its function compared whole), of a function of two arguments; what stands
    // in for it does what it did; no title code runs yet.
    unsafe { leonida_loader::call_site(last, &call, number_stored as *const () as usize) }.map_err(|e| e.to_string())?;
    // The last step marks from here on; the first mark goes.
    // SAFETY: three whole instructions that nobody jumps into and whose registers are made anew after them.
    let gone = unsafe { leonida_loader::patch(base + table.mark.rva, &mark[..], &vec![0x90; mark.len()]) };
    // (With the first one still there the title does as it always did, and marks twice.)
    gone.map_err(|e| format!("the first mark stays: {e}"))
}

/// Moves the mark in the image at `base` if there is a table for its build and the switch has not turned it off. Call
/// before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_LATE_MARK") {
        tracing::info!("late mark: off (LEONIDA_LATE_MARK)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.late_mark) else {
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { place(&table, base) } {
        Ok(()) => tracing::info!("hook: an entry of the title's pool counts as there once it is made (LEONIDA_LATE_MARK)"),
        Err(e) => tracing::warn!("late mark: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    /// The place's mark comes with its number, and no other place's word changes.
    #[test]
    fn the_last_step_marks_the_place() {
        const TAKEN: u32 = 0x1_FFFF;
        // The free places' words name the next one; the high bits are the place's own.
        let mut words = [0x40_0001u32, 0x40_0002, 0x40_0003, 0x40_0004];
        let mut pool = [0u64; 8];
        pool[WORDS_AT / 8] = words.as_mut_ptr() as u64;
        pool[MARK_AT / 8] = u64::from(TAKEN);
        let held = pool.as_ptr().cast::<u8>();
        POOL.store(&raw const held as usize, Ordering::Relaxed);
        let mut entry = 7u64;
        // SAFETY: the pool and the entry above.
        unsafe { number_stored(&mut entry, 2) };
        assert_eq!(entry, 2);
        // SAFETY: the words above.
        let words = unsafe { (&raw const words).read_volatile() };
        assert_eq!(words, [0x40_0001, 0x40_0002, 0x40_0003 | TAKEN, 0x40_0004]);
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read: the first mark is an `or` of
    /// the pool's mark into the place's word, what it leaves in registers is not used, and the last step is a store.
    #[test]
    fn the_first_mark_and_the_last_step_are_the_titles() {
        use iced_x86::{Decoder, DecoderOptions, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, Register};
        let t = leonida_game::hooks::hooks(BUILD).and_then(|h| h.late_mark).expect("the build's entry");
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let decode = |rva: usize, len: usize| -> Vec<Instruction> {
            let there = leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
            Decoder::with_ip(64, there, rva as u64, DecoderOptions::NONE).iter().collect()
        };
        let whole = decode(t.whole.rva, t.whole.entry.length());
        let at = |rva: usize| whole.iter().position(|i| i.ip() == rva as u64).expect("a whole instruction");
        let (first, last) = (at(t.mark.rva), at(t.last.rva));
        assert!(whole.iter().all(|i| i.near_branch64() <= t.mark.rva as u64
            || i.near_branch64() >= (t.mark.rva + t.mark.entry.length()) as u64));
        let mark = decode(t.mark.rva, t.mark.entry.length());
        let names: Vec<_> = mark.iter().map(Instruction::mnemonic).collect();
        assert_eq!(names, [Mnemonic::Mov, Mnemonic::Mov, Mnemonic::Or]);
        assert_eq!(mark[0].memory_displacement64(), MARK_AT as u64);
        assert_eq!(mark[1].memory_displacement64(), WORDS_AT as u64);
        assert_eq!(whole[last].near_branch64(), t.last.target as u64);
        // The two registers are written before they are read again.
        let mut info = InstructionInfoFactory::new();
        for register in [Register::RAX, Register::R8] {
            let next = whole[first + mark.len()..].iter().find_map(|i| {
                let used = info.info(i).used_registers().iter().filter(|u| u.register().full_register() == register);
                let accesses: Vec<_> = used.map(|u| u.access()).collect();
                (!accesses.is_empty()).then_some(accesses)
            });
            assert!(next.is_some_and(|a| a.iter().all(|a| *a == OpAccess::Write)), "{register:?}");
        }
        let store = decode(t.last.target, 4);
        assert_eq!((store[0].mnemonic(), store[1].mnemonic()), (Mnemonic::Mov, Mnemonic::Ret));
        assert_eq!((store[0].memory_base(), store[0].op1_register()), (Register::RCX, Register::RDX));
    }
}
