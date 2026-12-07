//! The title's alias pool made larger than the console's (`LEONIDA_ALIAS_POOL=1`, off by default).
//!
//! The title's render targets and pass buffers share one reservation, the alias pool, sized for the console it
//! sees. At the render sizes a PC is given they do not fit (another port measured 811 and 1293 MiB wanted of
//! 710) and the
//! title stops at a break. Here the page count its page allocation asks for is raised to [`POOL_PAGES`] and the
//! table of page numbers, which has room for 0x4000 pages in the image, is moved to memory of ours near it (the
//! four instructions that address it are aimed there). The build's hash and every byte replaced are compared
//! before anything is written (`detour::patch`); all four uses or none, and a pool that is not enlarged leaves
//! the title's own.
//!
//! This step only changes the size. The pool's pages are still committed as the title maps them (step 2,
//! `leonida-hle`'s `xmem`, leaves them uncommitted), so the three steps are meant to be switched on together.
//!
//! Off: no detour, no patch, nothing read of the title. Under `LEONIDA_EVENT_MEMORY` nothing is placed here either:
//! the application's hook of the heap and the pool owns the pool and says its size ([`given`]).

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// `LEONIDA_ALIAS_POOL=1`: the alias pool enlarged, its pages not committed, its host copies shared.
pub const ALIAS_POOL_ENV: &str = "LEONIDA_ALIAS_POOL";

/// The pool's pages of 64 KiB given to the title in place of the console's (2 GiB of addresses): the title
/// turns the count into bytes in 32 bits (`shl 16`). 0x8000 << 16 is 0x8000_0000: it fits 32 bits unsigned and
/// not signed. Not verified here (no disassembly is read): another port runs the title with this very count
/// (`ALIAS_PAGES = 0x8000`), so the title does not take it as a signed value on the paths it measured; a
/// tester who sees the pool refused or a break in the placer starts here.
pub const POOL_PAGES: u32 = 0x8000;

/// The build's places (1.0.2.1), from another port's table for the same executable: RVAs and a few bytes.
/// The instructions that load the page count (`mov eax, imm32` and `mov esi, imm32`): rva, opcode, the
/// console's count (Series S then Series X).
const COUNTS: [(usize, u8, u32); 2] = [(0x1D4_88AC, 0xB8, 0x1290), (0x1D4_88B1, 0xBE, 0x2C60)];
/// `g_mem_aliaspool_pages`, the page numbers a u64 each, room for 0x4000 before the next global.
const TABLE: usize = 0x75E_AEE0;
/// The four `lea reg, [rip + disp32]` that address it: rva and first three bytes.
const USES: [(usize, [u8; 3]); 4] = [
    (0x247_3FA1, [0x4C, 0x8D, 0x1D]),
    (0x247_4079, [0x4C, 0x8D, 0x1D]),
    (0x247_40EC, [0x4C, 0x8D, 0x1D]),
    (0x5EB_278D, [0x4C, 0x8D, 0x05]),
];

/// The pool's page count the title was given, 0 until [`place`] enlarged it.
static GIVEN: AtomicUsize = AtomicUsize::new(0);

/// Whether the switch asks for the enlarged pool.
pub fn asked() -> bool {
    std::env::var_os(ALIAS_POOL_ENV).is_some_and(|v| v != "0")
}

/// Whether an allocation of `n` physical pages is the pool's: the title was given [`POOL_PAGES`] by [`place`]
/// (the console's own counts, 0x1290 and 0x2C60, are other numbers) and `n` is that.
pub fn is_pool_allocation(n: usize) -> bool {
    let given = pool_pages();
    given != 0 && n == given
}

/// The pages of the pool the title was given in place of the console's, 0 when it was not enlarged.
pub fn pool_pages() -> usize {
    GIVEN.load(Relaxed)
}

/// The title was given `count` pages for its pool by the event memory's hook (the application's `capacities`,
/// `LEONIDA_EVENT_MEMORY`), which then owns the pool in place of [`place`]: the allocation of that count is the pool
/// ([`is_pool_allocation`], `leonida-hle`'s `xmem` leaves its views uncommitted). Call before the title runs.
pub fn given(count: usize) {
    GIVEN.store(count, Relaxed);
}

/// `lea reg, [rip + disp32]` of seven bytes (its first three bytes `head`) at `at`, aimed at `to`; `None` when
/// `to` is out of a 32-bit displacement's reach.
fn lea(at: usize, head: [u8; 3], to: usize) -> Option<[u8; 7]> {
    let disp = i32::try_from(to as i64 - (at + 7) as i64).ok()?;
    let mut code = [0u8; 7];
    code[..3].copy_from_slice(&head);
    code[3..].copy_from_slice(&disp.to_le_bytes());
    Some(code)
}

/// `mov reg, imm32` of five bytes with the count `n`.
fn mov(opcode: u8, n: u32) -> [u8; 5] {
    let mut code = [opcode; 5];
    code[1..].copy_from_slice(&n.to_le_bytes());
    code
}

/// Enlarges the pool of the image mapped at `base` whose original BLAKE3 is `hash`, when [`ALIAS_POOL_ENV`]
/// asks and the build is 1.0.2.1. Returns whether the title was given [`POOL_PAGES`].
///
/// # Safety
/// `base` is the mapped image whose original BLAKE3 is `hash`, and no title code is running yet.
pub(crate) unsafe fn place(base: usize, hash: &blake3::Hash) -> bool {
    if !asked() {
        return false;
    }
    // Under `LEONIDA_EVENT_MEMORY` the application's hook of the heap and the pool (`capacities`) moves the same
    // table and patches the same counts: one owner of the pool, so nothing is placed here.
    if crate::heap_events::asked() {
        tracing::info!(
            "{ALIAS_POOL_ENV}: not placed: the event memory's hook gives the title its alias pool ({})",
            crate::heap_events::EVENT_MEMORY_ENV
        );
        return false;
    }
    if !crate::hooks::is_build_1_0_2_1(hash) {
        tracing::debug!("{ALIAS_POOL_ENV}: not the 1.0.2.1 executable; the alias pool is the console's");
        return false;
    }
    let table = match crate::detour::near_data(base + TABLE, POOL_PAGES as usize * 8) {
        Ok(table) => table,
        Err(e) => {
            tracing::warn!("{ALIAS_POOL_ENV}: alias pool not enlarged: {e}");
            return false;
        }
    };
    let image = base + TABLE;
    let mut moved = 0;
    for &(rva, head) in &USES {
        let at = base + rva;
        let done = match (lea(at, head, image), lea(at, head, table)) {
            // SAFETY: this image (its hash), the bytes compared by `patch` before it writes, no title code yet.
            (Some(old), Some(new)) => unsafe { crate::detour::patch(at, &old, &new) }.map_err(|e| e.to_string()),
            _ => Err("the table of ours is out of reach".to_owned()),
        };
        if let Err(e) = done {
            tracing::warn!("{ALIAS_POOL_ENV}: alias pool not enlarged: its page table's use at title+{rva:#x}: {e}");
            break;
        }
        moved += 1;
    }
    if moved < USES.len() {
        // All four or none: the page allocation fills the table the placer reads.
        for &(rva, head) in &USES[..moved] {
            let at = base + rva;
            if let (Some(old), Some(new)) = (lea(at, head, image), lea(at, head, table)) {
                // SAFETY: as above; the bytes written a moment ago.
                let _ = unsafe { crate::detour::patch(at, &new, &old) };
            }
        }
        return false;
    }
    let counts = COUNTS
        .iter()
        .filter(|&&(rva, opcode, count)| {
            // SAFETY: as above.
            match unsafe { crate::detour::patch(base + rva, &mov(opcode, count), &mov(opcode, POOL_PAGES)) } {
                Ok(()) => true,
                Err(e) => {
                    tracing::warn!("{ALIAS_POOL_ENV}: page count at title+{rva:#x} not patched: {e}");
                    false
                }
            }
        })
        .count();
    if counts > 0 {
        GIVEN.store(POOL_PAGES as usize, Relaxed);
    }
    tracing::info!(
        pages = format_args!("{POOL_PAGES:#x}"),
        counts,
        table = format_args!("{table:#x}"),
        "alias pool enlarged ({ALIAS_POOL_ENV}): the console models' counts patched, its page table moved near the image"
    );
    counts > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lea_is_aimed_by_its_end() {
        let code = lea(0x1000, [0x4C, 0x8D, 0x1D], 0x2000).unwrap();
        assert_eq!(code[..3], [0x4C, 0x8D, 0x1D]);
        assert_eq!(i32::from_le_bytes(code[3..].try_into().unwrap()), 0x2000 - 0x1007);
        assert!(lea(0, [0; 3], usize::MAX / 2).is_none());
    }

    #[test]
    fn a_count_is_a_mov_with_its_immediate() {
        assert_eq!(mov(0xB8, 0x8000), [0xB8, 0x00, 0x80, 0x00, 0x00]);
        assert_eq!(mov(0xBE, 0x1290)[1..], 0x1290u32.to_le_bytes());
    }

    #[test]
    fn the_table_holds_the_pool() {
        // The title turns the count to bytes in 32 bits.
        assert!(u64::from(POOL_PAGES) << 16 <= u64::from(u32::MAX) + 1);
        assert!(POOL_PAGES as usize > 0x4000, "the image's own table holds 0x4000");
    }

    #[test]
    fn nothing_is_given_when_nothing_is_placed() {
        assert_eq!(pool_pages(), 0);
    }
}
