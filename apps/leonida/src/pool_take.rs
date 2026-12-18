//! The title's take from one of its element pools, made to return null when
//! the pool has nothing to give instead of stopping on an `int3`
//! (`leonida_game::hooks::PoolTake`).
//!
//! The take (title+0xC32580) pops the pool's lock-free free list. With the
//! list empty (head 0x1FFFE), or the pool's storage never made, it ran into
//! an `int3` and the process died with `0x80000003`. Its other exit, for a
//! key it does not know, is a null return, and every caller tests for that:
//! see the table's comment for the sites and how they were found. So the
//! `int3` is made a short jump to that null return.
//!
//! A detour in front of the take counts the nulls that came from the pool
//! (not those of an unknown key), and says the first and then every
//! [`SAY_EVERY`]th.
//!
//! On unless `LEONIDA_POOL_FULL_NULL` is `0`, `off`, `false` or `no`. Nothing
//! is placed unless both sites hold the bytes the table names.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use leonida_game::hooks::PoolTake;

/// The empty takes said after the first: every this many.
const SAY_EVERY: u64 = 500;

struct At {
    base: usize,
    table: PoolTake,
}

static AT: OnceLock<At> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static EMPTY: AtomicU64 = AtomicU64::new(0);

/// The take's signature (see `PoolTake`): `kind`, `source`, a pointer to the key, a flag (only
/// its low byte is defined) and one 32-bit stack argument; no sixth.
type Take = extern "system" fn(u32, usize, *const usize, usize, u32) -> usize;

/// Whether `LEONIDA_POOL_FULL_NULL` leaves the fix on (it does unless it is
/// `0`, `off`, `false` or `no`).
fn enabled(value: Option<&str>) -> bool {
    !matches!(
        value.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "off" | "false" | "no")
    )
}

/// Whether the `n`th empty take (from 1) is said.
fn said(n: u64) -> bool {
    n == 1 || (n != 0 && n.is_multiple_of(SAY_EVERY))
}

/// Whether a pool with this storage pointer and free-list head has nothing
/// to give: its storage was never made, or its list is empty.
fn has_nothing(storage: usize, head: u32, empty: u32) -> bool {
    storage == 0 || head == empty
}

/// Reads the pool the table's global points at; `None` before it is made.
///
/// # Safety
/// The table is for this image, so the global and the pool's fields exist.
unsafe fn pool_has_nothing(at: &At) -> Option<bool> {
    // SAFETY: a pointer-sized global of the title's image.
    let pool = unsafe { ((at.base + at.table.pool) as *const usize).read_volatile() };
    if pool == 0 {
        return None;
    }
    // SAFETY: the pool object, by the table.
    let storage = unsafe { ((pool + at.table.storage_at) as *const usize).read_volatile() };
    let head = unsafe { ((pool + at.table.head_at) as *const u32).read_volatile() };
    Some(has_nothing(storage, head, at.table.empty))
}

/// Counts a null the pool caused. Approximate: the pool is read after the take returned (another
/// thread may have given an element back or taken the last one meanwhile), only the one pool the
/// table names is looked at, and the count is not locked against the title's threads.
fn count_empty() {
    let Some(at) = AT.get() else { return };
    // SAFETY: the table matched the image before the detour was placed.
    if unsafe { pool_has_nothing(at) } != Some(true) {
        return;
    }
    let n = EMPTY.fetch_add(1, Ordering::Relaxed) + 1;
    if said(n) {
        tracing::info!(
            "pool take: an element pool had nothing to give and the take returned null instead of stopping the title; {n} so far (LEONIDA_POOL_FULL_NULL=0 turns this off)"
        );
    }
}

extern "system" fn take(
    kind: u32,
    source: usize,
    key: *const usize,
    flag: usize,
    extra: u32,
) -> usize {
    // SAFETY: stored by the detour before this hook can be reached.
    let original: Take = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    let got = original(kind, source, key, flag, extra);
    if got == 0 && !key.is_null() {
        count_empty();
    }
    got
}

/// What `install` did with the two sites.
#[derive(Debug, PartialEq, Eq)]
enum Placed {
    Nothing(String),
    JumpOnly(String),
    JumpAndCount,
}

/// Checks both sites, publishes the table, turns the `int3`, then detours
/// the take. A byte that differs places nothing; a detour that fails leaves
/// the turned `int3` (it stands alone) without the count.
fn place(
    take_bytes: &[u8],
    trap_bytes: &[u8],
    table: &PoolTake,
    publish: impl FnOnce(),
    turn: impl FnOnce() -> Result<(), String>,
    detour: impl FnOnce() -> Result<(), String>,
) -> Placed {
    if take_bytes != table.take.entry {
        return Placed::Nothing(format!(
            "title+{:#x} (the take) is not the code the table names",
            table.take.rva
        ));
    }
    if trap_bytes != table.trap.old {
        return Placed::Nothing(format!(
            "title+{:#x} (the trap) is not the code the table names",
            table.trap.rva
        ));
    }
    publish();
    if let Err(e) = turn() {
        return Placed::Nothing(format!(
            "the trap at title+{:#x} not turned: {e}",
            table.trap.rva + 7
        ));
    }
    match detour() {
        Ok(()) => Placed::JumpAndCount,
        Err(e) => Placed::JumpOnly(format!(
            "the take at title+{:#x} not detoured: {e}",
            table.take.rva
        )),
    }
}

/// Turns the take's `int3` into a jump to its null return, and counts the
/// nulls, in the image at `base`, if it is a build the table is for and the
/// switch has not turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !enabled(std::env::var("LEONIDA_POOL_FULL_NULL").ok().as_deref()) {
        tracing::info!("pool take: left as the title has it (LEONIDA_POOL_FULL_NULL)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.pool_take) else {
        tracing::debug!("hook: none for this build (pool take)");
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; reads of its code.
    let take_bytes = unsafe {
        std::slice::from_raw_parts((base + table.take.rva) as *const u8, table.take.entry.len())
    };
    let trap_bytes = unsafe {
        std::slice::from_raw_parts((base + table.trap.rva) as *const u8, table.trap.old.len())
    };
    let placed = place(
        take_bytes,
        trap_bytes,
        &table,
        || {
            let _ = AT.set(At { base, table });
        },
        // SAFETY: the bytes were compared above, and no title code runs yet.
        || {
            unsafe { leonida_loader::patch(base + table.trap.rva, table.trap.old, table.trap.new) }
                .map_err(|e| e.to_string())
        },
        // SAFETY: the prologue was compared above (whole instructions, no relative operand);
        // `take` has the function's signature; no title code runs yet.
        || {
            unsafe {
                leonida_loader::detour(
                    base + table.take.rva,
                    table.take.entry,
                    table.take.rip_relative,
                    take as *const () as usize,
                    &ORIGINAL,
                )
            }
            .map_err(|e| e.to_string())
        },
    );
    match placed {
        Placed::JumpAndCount => tracing::info!(
            "hook: a pool take with nothing to give returns null instead of stopping the title; the nulls are counted"
        ),
        Placed::JumpOnly(why) => tracing::warn!(
            "hook: a pool take with nothing to give returns null, but {why}; the nulls are not counted"
        ),
        Placed::Nothing(why) => {
            tracing::warn!("hook: {why}; a pool take with nothing to give still stops the title")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, Mnemonic};

    const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    fn table() -> PoolTake {
        leonida_game::hooks::hooks(BUILD)
            .and_then(|h| h.pool_take)
            .expect("the build's pool_take entry")
    }

    fn decode(bytes: &[u8], at: u64) -> Vec<(Mnemonic, u64)> {
        let mut d = Decoder::with_ip(64, bytes, at, DecoderOptions::NONE);
        let mut out = Vec::new();
        while d.can_decode() {
            let i = d.decode();
            out.push((
                i.mnemonic(),
                if i.is_jmp_short_or_near() {
                    i.near_branch_target()
                } else {
                    0
                },
            ));
        }
        out
    }

    #[test]
    fn the_switch_is_on_unless_turned_off() {
        for no in ["0", " off ", "FALSE", "no"] {
            assert!(!enabled(Some(no)), "{no}");
        }
        for yes in [None, Some(""), Some("1"), Some(" on ")] {
            assert!(enabled(yes), "{yes:?}");
        }
    }

    #[test]
    fn the_first_empty_take_is_said_and_then_every_so_many() {
        let said_at: Vec<u64> = (1..=1500).filter(|&n| said(n)).collect();
        assert_eq!(said_at, [1, 500, 1000, 1500]);
        assert!(!said(0));
    }

    #[test]
    fn a_pool_has_nothing_when_unbacked_or_its_list_is_empty() {
        let t = table();
        assert!(has_nothing(0, 3, t.empty));
        assert!(has_nothing(0x1000, t.empty, t.empty));
        assert!(!has_nothing(0x1000, 3, t.empty));
        // Only the low 32 bits of the head's word are the index: the reader takes a u32.
        assert_eq!(t.empty, 0x1_FFFE);
    }

    /// The table's window: the old bytes end in the `int3` the checks branch to; the new bytes
    /// replace only that `int3` and the byte after with a jump that lands on the `xor edi, edi`
    /// of the null return at the window's start.
    #[test]
    fn the_trap_becomes_a_jump_to_the_null_return() {
        let t = table();
        let at = t.trap.rva as u64;
        assert_eq!(t.trap.old.len(), t.trap.new.len());
        assert_eq!(t.trap.old[7], 0xCC, "the trap is an int3");
        assert_eq!(
            &t.trap.old[..7],
            &t.trap.new[..7],
            "the null return is left as it is"
        );
        let old = decode(t.trap.old, at);
        assert_eq!(old[0].0, Mnemonic::Xor);
        assert_eq!(old[1].0, Mnemonic::Jmp);
        assert_eq!(old[2].0, Mnemonic::Int3);
        let new = decode(t.trap.new, at);
        assert_eq!(new[2].0, Mnemonic::Jmp, "the int3 is now a jump");
        assert_eq!(new[2].1, at, "it lands on the null return's xor edi, edi");
        // The jump stays inside the window's ten bytes, and what follows it is not run.
        let changed: Vec<usize> = (0..10)
            .filter(|&i| t.trap.old[i] != t.trap.new[i])
            .collect();
        assert_eq!(
            changed,
            [7, 8],
            "only the int3 and the byte the short jump needs"
        );
        assert_eq!(
            t.trap.new[9], t.trap.old[9],
            "the window's last byte is left as it is"
        );
    }

    #[test]
    fn the_take_prologue_meets_the_detour_rules() {
        let t = table();
        assert!((5..=19).contains(&t.take.entry.len()));
        assert!(t.take.rip_relative.is_empty());
        let ops = decode(t.take.entry, t.take.rva as u64);
        assert_eq!(ops.len(), 6, "six whole pushes");
        assert!(ops.iter().all(|(m, _)| *m == Mnemonic::Push));
    }

    #[test]
    fn the_trap_lies_inside_the_take() {
        let t = table();
        assert!(t.trap.rva > t.take.rva && t.trap.rva + t.trap.old.len() < t.take.rva + 0x170);
    }

    #[test]
    fn retail_bytes_place_both_in_order_and_publish_first() {
        let t = table();
        let steps = std::cell::RefCell::new(Vec::new());
        let placed = place(
            t.take.entry,
            t.trap.old,
            &t,
            || steps.borrow_mut().push("publish"),
            || {
                steps.borrow_mut().push("turn");
                Ok(())
            },
            || {
                steps.borrow_mut().push("detour");
                Ok(())
            },
        );
        assert_eq!(placed, Placed::JumpAndCount);
        assert_eq!(*steps.borrow(), ["publish", "turn", "detour"]);
    }

    #[test]
    fn other_bytes_at_either_site_place_nothing() {
        let t = table();
        let mut take = t.take.entry.to_vec();
        take[0] ^= 1;
        let mut trap = t.trap.old.to_vec();
        trap[2] = 0x90;
        for (take_bytes, trap_bytes) in [
            (&take[..], t.trap.old),
            (t.take.entry, &trap[..]),
            (t.take.entry, t.trap.new),
        ] {
            let steps = std::cell::RefCell::new(Vec::<&str>::new());
            let placed = place(
                take_bytes,
                trap_bytes,
                &t,
                || steps.borrow_mut().push("publish"),
                || {
                    steps.borrow_mut().push("turn");
                    Ok(())
                },
                || {
                    steps.borrow_mut().push("detour");
                    Ok(())
                },
            );
            assert!(matches!(placed, Placed::Nothing(_)), "{placed:?}");
            assert!(steps.borrow().is_empty());
        }
    }

    #[test]
    fn a_failed_detour_keeps_the_jump_and_a_failed_turn_stops_there() {
        let t = table();
        let placed = place(
            t.take.entry,
            t.trap.old,
            &t,
            || {},
            || Ok(()),
            || Err("no room".into()),
        );
        assert!(
            matches!(placed, Placed::JumpOnly(ref why) if why.contains("no room")),
            "{placed:?}"
        );
        let detoured = std::cell::Cell::new(false);
        let placed = place(
            t.take.entry,
            t.trap.old,
            &t,
            || {},
            || Err("protect".into()),
            || {
                detoured.set(true);
                Ok(())
            },
        );
        assert!(
            matches!(placed, Placed::Nothing(ref why) if why.contains("protect")),
            "{placed:?}"
        );
        assert!(!detoured.get());
    }

    #[cfg(windows)]
    mod run {
        use super::*;
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };

        /// Where the table's window sits in the fixture, and where its `jmp rel32` lands.
        const WINDOW: usize = 0x20;
        const EPILOGUE: usize = WINDOW + 7 + 0xA6;

        /// A function shaped like the take's exits: `f(x) -> x`, except that `x == 0` goes to the
        /// window's trap, as the take's checks do. The window is the table's `window` bytes; its
        /// null return jumps to the epilogue.
        fn fixture(window: &[u8]) -> Vec<u8> {
            let mut code = vec![0xCCu8; EPILOGUE + 4];
            // mov rdi, rcx; test rcx, rcx; je trap (window + 7)
            let head: &[u8] = &[
                0x48,
                0x89,
                0xCF,
                0x48,
                0x85,
                0xC9,
                0x74,
                (WINDOW + 7 - 8) as u8,
            ];
            code[..head.len()].copy_from_slice(head);
            // otherwise: jmp epilogue
            let from = head.len() + 5;
            code[head.len()] = 0xE9;
            code[head.len() + 1..from].copy_from_slice(&((EPILOGUE - from) as i32).to_le_bytes());
            code[WINDOW..WINDOW + window.len()].copy_from_slice(window);
            // mov rax, rdi; ret
            code[EPILOGUE..].copy_from_slice(&[0x48, 0x89, 0xF8, 0xC3]);
            code
        }

        fn run(window: &[u8], x: usize, patch: Option<(&[u8], &[u8])>) -> usize {
            let code = fixture(window);
            // SAFETY: a page of our own, made executable, freed below.
            let page = unsafe {
                VirtualAlloc(
                    std::ptr::null(),
                    4096,
                    MEM_COMMIT | MEM_RESERVE,
                    PAGE_EXECUTE_READWRITE,
                )
            } as *mut u8;
            assert!(!page.is_null());
            unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), page, code.len()) };
            if let Some((old, new)) = patch {
                // The call `install` makes.
                unsafe { leonida_loader::patch(page as usize + WINDOW, old, new) }
                    .expect("the window holds the table's bytes");
            }
            let f: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(page) };
            let got = f(x);
            unsafe { VirtualFree(page.cast(), 0, MEM_RELEASE) };
            got
        }

        #[test]
        fn the_unturned_window_stops_where_the_title_stopped() {
            let t = table();
            let code = fixture(t.trap.old);
            // The branch of the empty case lands on the int3 (not run here: it would end the test).
            assert_eq!(code[7] as usize + 8, WINDOW + 7);
            assert_eq!(code[WINDOW + 7], 0xCC);
        }

        #[test]
        fn the_turned_window_returns_null_for_the_empty_case_and_passes_the_rest() {
            let t = table();
            let old = (t.trap.old, t.trap.new);
            assert_eq!(run(t.trap.old, 0, Some(old)), 0);
            assert_eq!(run(t.trap.old, 0x1234, Some(old)), 0x1234);
        }
    }
}
