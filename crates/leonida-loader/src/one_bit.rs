//! An address that is right but for one bit, said in the crash report.
//!
//! A processor takes no address whose top 17 bits differ. A register that has one of them set, and is an address of
//! this process without it, got that bit from no program error one knows of: a pointer written over, freed or never
//! set differs in many. It is what memory or a processor that makes mistakes does (too fast, too hot, or worn), and the
//! fault then moves from place to place, so that no two reports have the same address. Said as a hint, not as proof.

use windows_sys::Win32::System::Diagnostics::Debug::CONTEXT;

use crate::crash::diagnostic_read;

/// The first bit an address of a program has not.
const FIRST: u32 = 47;

/// `value` without its one bit too many, if it has just one and is an address `mapped` knows without it.
fn without_it(value: u64, mapped: impl Fn(u64) -> bool) -> Option<(u32, u64)> {
    let above = value >> FIRST;
    if above.count_ones() != 1 {
        return None;
    }
    let bit = FIRST + above.trailing_zeros();
    let address = value ^ (1 << bit);
    (address >= 0x1_0000 && mapped(address)).then_some((bit, address))
}

/// The line for the crash report, for the first register that has such an address.
pub(crate) fn for_the_report(ctx: &CONTEXT) -> Option<String> {
    let registers = [
        ("rax", ctx.Rax),
        ("rbx", ctx.Rbx),
        ("rcx", ctx.Rcx),
        ("rdx", ctx.Rdx),
        ("rsi", ctx.Rsi),
        ("rdi", ctx.Rdi),
        ("rbp", ctx.Rbp),
        ("r8", ctx.R8),
        ("r9", ctx.R9),
        ("r10", ctx.R10),
        ("r11", ctx.R11),
        ("r12", ctx.R12),
        ("r13", ctx.R13),
        ("r14", ctx.R14),
        ("r15", ctx.R15),
    ];
    let mapped = |address: u64| diagnostic_read(address as usize, &mut [0]);
    registers.into_iter().find_map(|(name, value)| {
        let (bit, address) = without_it(value, mapped)?;
        Some(format!(
            "  {name} is the address {address:#x} but for one bit (bit {bit}): the PC's memory or processor may be making \
             mistakes (overclock, XMP or EXPO, heat); Windows' memory test (mdsched.exe) can tell"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_bit_too_many_is_said_and_nothing_else_is() {
        let here = |address: u64| address == 0x170_0e05_e7a0;
        assert_eq!(without_it(0x1000_0170_0e05_e7a0, here), Some((60, 0x170_0e05_e7a0)));
        assert_eq!(without_it(0x170_0e05_e7a0, here), None, "a good address");
        assert_eq!(without_it(0x3000_0170_0e05_e7a0, here), None, "two bits");
        assert_eq!(without_it(0x1000_0170_0e05_e7a8, here), None, "no address without it either");
        assert_eq!(without_it(0x1000_0000_0000_0128, |_| true), None, "a small number is no address");
        assert_eq!(without_it(u64::MAX, |_| true), None);
    }

    #[test]
    fn the_report_names_the_register() {
        // SAFETY: numbers and arrays of bytes.
        let mut ctx: CONTEXT = unsafe { std::mem::zeroed() };
        assert_eq!(for_the_report(&ctx), None);
        let thing = Box::new(7u64);
        let address = &raw const *thing as u64;
        ctx.Rcx = address;
        assert_eq!(for_the_report(&ctx), None);
        ctx.Rsi = address | 1 << 60;
        let said = for_the_report(&ctx).unwrap();
        assert!(said.contains("rsi") && said.contains(&format!("{address:#x}")) && said.contains("bit 60"), "{said}");
    }
}
