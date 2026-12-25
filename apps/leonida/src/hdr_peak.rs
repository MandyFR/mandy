//! The hook under the HDR highlights' peak (`leonida_hle::settings::highlights`, `LEONIDA_HDR_SCREEN_PEAK`,
//! `leonida_game::hooks::Hooks::hdr_settings`).
//!
//! One function of the title takes its four HDR settings, a listener of its settings manager given the block before
//! and the block now: it compares them, and makes its tone curve from the new ones. It is the only place the peak
//! is taken from. Where the peak to draw for is not the one in the block, the function is given a copy of
//! the block with it ([`give`]); the title's own block is left as it is.
//!
//! On by default; `LEONIDA_HDR_SCREEN_PEAK=0` (or `off`) places nothing. Without HDR the peak is never another.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use leonida_game::settings::BLOCK_SIZE;
use leonida_hle::settings::highlights;

/// `(the block before, the block now)`.
type Take = extern "system" fn(*const u8, *const u8);

/// The title's function as it was.
static TAKE: AtomicUsize = AtomicUsize::new(0);
/// Where a block holds the peak.
static PEAK_AT: OnceLock<usize> = OnceLock::new();

/// A settings block of ours, aligned as the title's.
#[repr(C, align(16))]
struct Block([u8; BLOCK_SIZE]);

impl Block {
    /// The block at `block` with another peak.
    ///
    /// # Safety
    /// `block` is a settings block, whole.
    unsafe fn with_peak(block: *const u8, at: usize, peak: u32) -> Self {
        // SAFETY: this function's contract.
        let mut copy = Self(unsafe { block.cast::<[u8; BLOCK_SIZE]>().read() });
        copy.0[at..at + 4].copy_from_slice(&peak.to_le_bytes());
        copy
    }
}

/// Runs `title` on the two blocks, `now` with the peak `peak_of` makes of its own.
///
/// # Safety
/// Both are settings blocks, whole.
unsafe fn give(
    before: *const u8,
    now: *const u8,
    at: usize,
    peak_of: impl FnOnce(u32) -> u32,
    title: impl FnOnce(*const u8, *const u8),
) {
    // SAFETY: this function's contract, here and below.
    let kept = unsafe { now.add(at).cast::<u32>().read_unaligned() };
    let peak = peak_of(kept);
    if peak == kept {
        return title(before, now);
    }
    let copy = unsafe { Block::with_peak(now, at, peak) };
    title(before, copy.0.as_ptr());
}

fn title() -> Take {
    // SAFETY: stored by the detour before anything here can be reached; the title's function has this signature.
    unsafe { std::mem::transmute(TAKE.load(Ordering::Acquire)) }
}

/// In place of the title's function.
extern "system" fn taken(before: *const u8, now: *const u8) {
    match PEAK_AT.get() {
        // SAFETY: the settings manager's two blocks.
        Some(&at) => unsafe {
            give(before, now, at, highlights::given, |before, now| {
                title()(before, now)
            })
        },
        None => title()(before, now),
    }
}

/// Has the title take the HDR settings of `block` though they have not changed.
///
/// # Safety
/// `block` is a settings block, whole.
unsafe fn again(block: *const u8) {
    let Some(&at) = PEAK_AT.get() else { return };
    // One before that has no peak: the title compares the two, and does nothing where they are alike.
    // SAFETY: this function's contract.
    let before = unsafe { Block::with_peak(block, at, 0) };
    taken(before.0.as_ptr(), block);
}

/// Places the hook in the image at `base` if there is one for its build and the switch has not turned it off.
/// Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_HDR_SCREEN_PEAK") {
        tracing::info!(
            "HDR: the title's highlights are drawn for the peak in its settings (LEONIDA_HDR_SCREEN_PEAK=0)"
        );
        return;
    }
    let hooks = leonida_game::hooks::hooks(blake3_hex);
    let (Some(f), Some(manager), Some(at)) = (
        hooks.and_then(|h| h.hdr_settings),
        hooks.and_then(|h| h.settings.as_ref()),
        highlights::peak_at(),
    ) else {
        tracing::warn!(
            "hook: none for this build (the HDR highlights' peak): they are drawn for the peak in the title's settings"
        );
        return;
    };
    let _ = PEAK_AT.set(at);
    // SAFETY: the table is for this exact image (its hash), mapped at `base`, its entry compared by the call; the
    // replacement has the function's signature and no title code runs yet.
    match unsafe {
        leonida_loader::detour(
            base + f.rva,
            &f.entry,
            f.rip_relative,
            taken as *const () as usize,
            &TAKE,
        )
    } {
        Ok(()) => {
            highlights::hooked(manager.current_at, again);
            tracing::info!(
                "hook: with HDR, highlights no brighter than the screen where the player chose no peak (LEONIDA_HDR_SCREEN_PEAK)"
            );
        }
        Err(e) => tracing::warn!(
            "HDR: title+{:#x} not hooked: {e}; highlights are drawn for the peak in the title's settings",
            f.rva
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: usize = 0x484;

    fn block(peak: u32) -> Block {
        let mut block = Block(std::array::from_fn(|i| i as u8));
        block.0[AT..AT + 4].copy_from_slice(&peak.to_le_bytes());
        block
    }

    /// What the title was given: the block before, and the block now, whole.
    fn given(before: &Block, now: &Block, peak: u32) -> (*const u8, Vec<u8>) {
        let mut seen = None;
        // SAFETY: two blocks of ours; what the title is given is one too.
        unsafe {
            give(
                before.0.as_ptr(),
                now.0.as_ptr(),
                AT,
                |_| peak,
                |b, n| {
                    seen = Some((b, std::slice::from_raw_parts(n, BLOCK_SIZE).to_vec()));
                },
            );
        }
        seen.expect("the title's function runs")
    }

    #[test]
    fn the_title_takes_the_screen_s_peak_and_its_settings_keep_theirs() {
        let (before, now) = (block(1000), block(1000));
        let (first, taken) = given(&before, &now, 603);
        assert_eq!(first, before.0.as_ptr());
        assert!(taken == block(603).0, "the peak alone is another");
        assert!(now.0 == block(1000).0, "the title's own block is as it was");
        // The same peak: the very block.
        assert!(given(&before, &now, 1000).1 == now.0);
    }

    #[test]
    fn the_title_finds_a_change_where_there_is_none_in_its_settings() {
        let now = block(1000);
        // SAFETY: a block of ours.
        let before = unsafe { Block::with_peak(now.0.as_ptr(), AT, 0) };
        for peak in [603, 1000] {
            let taken = given(&before, &now, peak).1;
            assert_ne!(taken[AT..AT + 4], before.0[AT..AT + 4], "{peak}");
        }
        assert_eq!(highlights::peak_at(), Some(AT));
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read, and no byte of it is said:
    /// the function reads the block now in `rdx` and the one before in `rcx`, at the peak's place among four, and it is
    /// given to the title's settings manager as a listener.
    #[test]
    fn the_title_takes_the_peak_from_the_block_now() {
        use iced_x86::{Decoder, DecoderOptions, Mnemonic, Register};
        let Some(file) = leonida_core::title_code::player_copy() else {
            return;
        };
        let f = leonida_game::hooks::hooks(crate::hooks::RETAIL_BUILD)
            .and_then(|h| h.hdr_settings)
            .expect("the build's entry");
        let code = |rva: usize, len: usize| {
            let bytes = leonida_core::title_code::in_file(&file, rva, len).expect("in the file");
            Decoder::with_ip(64, bytes, rva as u64, DecoderOptions::NONE)
                .into_iter()
                .collect::<Vec<_>>()
        };
        let whole = code(f.rva, 0x99);
        assert_eq!(whole.last().map(|i| i.mnemonic()), Some(Mnemonic::Ret));
        // The entry moved is whole instructions, and no branch comes back into it.
        assert!(
            whole
                .iter()
                .any(|i| i.ip() as usize == f.rva + f.entry.length())
        );
        assert!(
            whole
                .iter()
                .filter(|i| i.is_jcc_short_or_near())
                .all(|i| i.near_branch64() as usize >= f.rva + f.entry.length())
        );
        let of = |base: Register| {
            whole
                .iter()
                .filter(|i| i.memory_base() == base)
                .map(|i| i.memory_displacement64() as usize)
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(
            of(Register::RCX),
            [0x474, AT, 0x488, 0x490].into(),
            "before"
        );
        assert!(
            whole
                .iter()
                .any(|i| i.op0_register() == Register::RSI && i.op1_register() == Register::RDX)
        );
        assert!(
            of(Register::RSI).is_superset(&[0x474, AT, 0x488].into()),
            "now"
        );
        let listener = code(0x1E7_7B42, 7);
        assert_eq!(
            (
                listener[0].mnemonic(),
                listener[0].ip_rel_memory_address() as usize
            ),
            (Mnemonic::Lea, f.rva)
        );
    }
}
