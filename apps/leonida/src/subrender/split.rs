//! `LEONIDA_PHASE_SPLIT` (off): the title's lighting phase is recorded in
//! two to four pieces at the same time, and with `LEONIDA_PHASE_SPLIT_11=1`
//! phase 11 in two.
//!
//! The title records a render phase as one task. Lighting (phase 1, one task
//! of 19 lists) takes 18 to 28 ms of a 35 ms frame on one recording thread,
//! and the frame waits for it even when it starts first (`super::longfirst`).
//!
//! # How a phase is divided
//!
//! The phase's function is a straight run of passes behind a prologue (the
//! thread's viewport, the pass's number, a few barriers) and an epilogue. A
//! cut lies where no render target is bound and no branch crosses:
//!
//! | piece | passes (the title's marks) | of 2 | of 3 | of 4 |
//! |---|---|---|---|---|
//! | first | prologue, 3F to the depth copy behind 46 | A | A | A1 |
//! | | from `title+0x15b5120`, 47, 48 | A | A | A2 |
//! | | 49 to 4B | B | B | B |
//! | last | from `title+0x15b63ab`, 4E to 53 | B | C | C |
//!
//! Phase 11: marks 58 to 6C, and 6D to 6F.
//!
//! Every piece is the title's own function called again on its own thread and
//! context: at mark 3F (58) a later piece jumps to where it begins, and where
//! a piece ends it jumps to the epilogue. So the prologue runs once per piece.
//! It holds no draw: a viewport, eight fixed barriers and a list of them.
//!
//! **The order of submission** is the title's. The pieces are phases of their
//! own in its list, right behind the one they come from, so its render thread
//! makes their tasks, waits for them and submits their lists in the order the
//! whole phase had them.
//!
//! # What could make the picture differ, and what is done about it
//!
//! - *Textures' layouts at the seam.* A list's first use of a texture is
//!   stated by the title in a list submitted ahead of it, between any two
//!   tasks; the pieces are tasks like the others. Writes in the same layout on
//!   both sides of a seam need an order too: each later piece begins with a
//!   barrier for everything before it.
//! - *The title's own memory.* Read off the code: every function the pieces
//!   call, by the addresses it writes and reads. Functions called through
//!   pointers are not followed, nor what is reached through a pointer. What
//!   one piece writes and another uses, beside what other phases use at the
//!   same time anyway:
//!   - `0x8769d2c`, `0x8769dc4`: written before mark 47, read behind mark 4F.
//!     `0x8d422a0`, `0x8d422b0`: read by A until `title+0x15b5a72`, written
//!     behind mark 4F. So C begins once A is at `title+0x15b5a86`
//!     ([`Turns::PASSED`]). Mark 47 is too early: the last read is behind it.
//!   - The batch renderer's state (`title+0x146c320`), used by the mirrors in
//!     B and near the end of C: C waits there for A and B.
//!   - `0x9dd8f64`, by which the shadows' names are chosen: cleared while A
//!     draws a nested scene, read by A2, B and C. A frame that has the nested
//!     scene keeps the whole phase ([`nested_scene`]).
//! - *The thread's words* at `tls+0x9a0..0x9a5`, set by A for its thread: set
//!   to the same for the later pieces.
//! - *What is bound by name.* A context starts every phase with nothing bound.
//!   What A binds and a later piece reads is bound again at its start, by the
//!   title's functions: the G-buffer, depth, the fixed constants, and in the
//!   mirrors' pass their two blocks of constants, without which mirrors are
//!   black. Reading the code does not tell whether that is all: [`names`]
//!   compares what the pieces read as nothing with what the whole phase does.
//! - *The context's draw state* (blend factor, masks, the depth, raster and
//!   blend states, the viewport). The title's passes put back what they change,
//!   so a piece finds at its start what the whole phase has at the cut. While
//!   the phase is whole the two are compared ([`state_of`]) and the 30 s line
//!   says where they differ; nothing is decided by it.
//! - *The viewport.* The phase keeps one viewport object, at `this + 0x780`, and
//!   its passes write matrices into it and upload it. Each piece has a copy of
//!   its own ([`on_light_vp`]).
//! - *The lock on the render targets*, a state of the title's: A1 lets go of it
//!   (`title+0x15b511b`) and C takes it at its start, so C begins once A1 has
//!   left the title too ([`Turns::A1_DONE`]).
//! - *The scene's colour in phase 11.* The sky writes it in the second piece,
//!   and the title says so before the cut, on A's list: said again on B's
//!   ([`track_scene_colour`]), or the change to a render target behind it
//!   is stated ahead of the sky.
//! - *The shared tables.* The first to bind one of the title's global blocks in
//!   a frame runs the block's function, which binds a set of names into that
//!   context, and fills the table all use. If a later piece was first, the
//!   earlier one runs the block's function too ([`block_bound`]), so that it
//!   has the names it has in the whole phase.
//! - *Render targets left open.* Phase 11's first piece ends with the flag of
//!   its context cleared, and by the last step of the phase, so that the
//!   thread's pass ends as it began.
//! - *Transient pages and the per-list caches* belong to a task's context; a
//!   piece shares none with another. One task more holds its own pages; the
//!   title's shares for the oldest tasks are as they were.
//! - *The long phases first.* A later piece is not started ahead of one it
//!   waits for ([`behind`]), and its waits do not count as its length.
//!
//! **The whole phase stays** (and is counted) when the pieces of the frame
//! before are not done, the list is not as expected, the nested scene is on,
//! in the first [`names::LEARN`] frames, and for good once [`names`] found a
//! name the pieces lack. If the code at one of the places below is not the
//! build's (its length and hash), nothing is replaced.

use std::cell::{Cell, UnsafeCell};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

use leonida_core::title_code::{Code, call_bytes};
use leonida_game::subrender::Subrender;

mod names;

/// The build the places below are of, by its `frame_run_render_phases`.
const RUN_PHASES_RVA: usize = 0x43C_38A0;

#[derive(Clone, Copy)]
struct ByteCheck {
    name: &'static str,
    rva: usize,
    expected: Code,
}

#[derive(Clone, Copy)]
struct CallSitePatch {
    name: &'static str,
    rva: usize,
    /// What the call there calls.
    target: usize,
}

impl CallSitePatch {
    /// The title's `call target`.
    const fn expected(&self) -> [u8; 5] {
        call_bytes(self.rva, self.target)
    }
}

const FREE_PHASE_RVA: usize = 0x4EA_5B20;
const FREE_PHASE_ENTRY: Code = Code::new(7, 0xe38b_79e4_3fe6_f432);
const FREE_PHASE_CHECKS: [ByteCheck; 2] = [
    ByteCheck { name: "free_phase entry", rva: FREE_PHASE_RVA, expected: FREE_PHASE_ENTRY },
    // `mov qword ptr [rax + 0x10e8], 0`, done by `safe_free_phase` too.
    ByteCheck {
        name: "free_phase tls clear",
        rva: 0x4EA_5B43,
        expected: Code::new(11, 0xc863_5068_d23f_fec8),
    },
];

const SITE_LIGHT_VP: CallSitePatch = CallSitePatch { name: "light_vp", rva: 0x15B_4B3A, target: 0x500_3EE0 };
const SITE_LIGHT_3F: CallSitePatch = CallSitePatch { name: "light_at_3f", rva: 0x15B_4B71, target: 0x36_9A50 };
const SITE_LIGHT_5120: CallSitePatch = CallSitePatch { name: "light_at_5120", rva: 0x15B_5120, target: 0x50C_CB70 };
const SITE_LIGHT_47: CallSitePatch = CallSitePatch { name: "light_at_47", rva: 0x15B_58AE, target: 0x36_9A50 };
const SITE_LIGHT_5A86: CallSitePatch = CallSitePatch { name: "light_at_5a86", rva: 0x15B_5A86, target: 0x200_CB00 };
const SITE_LIGHT_49: CallSitePatch = CallSitePatch { name: "light_at_49", rva: 0x15B_5C66, target: 0x36_9A50 };
const SITE_LIGHT_49B: CallSitePatch = CallSitePatch { name: "light_at_49b", rva: 0x15B_6207, target: 0x329_8510 };
const SITE_LIGHT_63B4: CallSitePatch = CallSitePatch { name: "light_at_63b4", rva: 0x15B_63B4, target: 0x52D_22E0 };
const SITE_LIGHT_4E: CallSitePatch = CallSitePatch { name: "light_at_4e", rva: 0x15B_644A, target: 0x36_9A50 };
const SITE_LIGHT_6C53: CallSitePatch = CallSitePatch { name: "light_at_6c53", rva: 0x15B_6C53, target: 0x512_97D0 };

const LIGHT_FN: usize = 0x15B_4AA0;
const LIGHT_BODY: usize = 0x15B_4AB0;
const LIGHT_EPILOG: usize = 0x15B_6D84;
const LIGHT_A2: usize = 0x15B_5120;
const LIGHT_B: usize = 0x15B_5C3C;
const LIGHT_C: usize = 0x15B_63AB;

/// The functions a piece calls at its start, by their first bytes, and where
/// a context keeps what is bound by name.
const CALLED_CHECKS: [ByteCheck; 9] = [
    ByteCheck { name: "mark", rva: 0x36_9A50, expected: Code::new(6, 0x8f01_0f00_e3b4_ee83) },
    ByteCheck { name: "begin the list", rva: 0x18_8430, expected: Code::new(9, 0x1c97_65a5_486c_d103) },
    ByteCheck { name: "bind the g-buffer", rva: 0x50D_0D10, expected: Code::new(9, 0x1c97_65a5_486c_d103) },
    ByteCheck { name: "bind depth", rva: 0x50C_CB70, expected: Code::new(4, 0x841e_77da_4041_ff78) },
    ByteCheck { name: "bind constants 1", rva: 0x1D_9C50, expected: Code::new(6, 0x8f01_0f00_e3b4_ee83) },
    ByteCheck { name: "bind constants 2", rva: 0x1D_9CF0, expected: Code::new(6, 0x8f01_0f00_e3b4_ee83) },
    ByteCheck { name: "bind constants 3", rva: 0x357_4440, expected: Code::new(6, 0x8f01_0f00_e3b4_ee83) },
    ByteCheck { name: "note a binding", rva: 0x4DA_8E20, expected: Code::new(9, 0xddfa_5418_928a_1ff7) },
    // What clears the slots by name at every phase's end: the starts of the
    // five arrays (0x40, 0x39c0, 0x5540, 0x6200, 0x70c0).
    ByteCheck {
        name: "the slots by name",
        rva: 0x4E8_AA10,
        expected: Code::new(32, 0xcc65_cdaa_0207_f9bb),
    },
];
const LIGHT_2WAY_TARGET_CHECKS: [ByteCheck; 10] = [
    // `lea rcx, [rbx + 0x780]; mov [rsp + 0x98], rcx`, ahead of `SITE_LIGHT_VP`.
    ByteCheck { name: "lighting viewport", rva: 0x15B_4B2B, expected: Code::new(15, 0xe843_552c_9a51_0be1) },
    ByteCheck { name: "lighting entry", rva: LIGHT_FN, expected: Code::new(5, 0x0a97_e4ec_9849_6a1f) },
    ByteCheck { name: "lighting body", rva: LIGHT_BODY, expected: Code::new(8, 0x1d8c_6e68_bc55_19d1) },
    ByteCheck { name: "lighting epilog", rva: LIGHT_EPILOG, expected: Code::new(10, 0x8662_0d7d_47ba_9796) },
    // `mov rdi, rbx` (`this`), which B and C are entered behind.
    ByteCheck { name: "lighting rdi", rva: 0x15B_59ED, expected: Code::new(3, 0x4ac1_9f19_ced3_307f) },
    // The nested scene's switch: `movsxd rcx, [index]; lea rax, [records];
    // xor rcx, 1; imul rcx, rcx, 0x3360; test byte [rcx + rax + 0x61b0], 1`.
    ByteCheck {
        name: "nested scene",
        rva: 0xFE_46E7,
        expected: Code::new(33, 0xdb8f_c85e_bc1c_eecd),
    },
    // The thread's words: `mov [rax + 0x9a0], ecx`; `[rax + 0x9a4] = 1`, `[rax + 0x9a5] = 0`.
    ByteCheck { name: "reflections' quality", rva: 0x358_F5C3, expected: Code::new(6, 0xaece_a032_325f_ac97) },
    ByteCheck {
        name: "reflections' words",
        rva: 0x359_8F09,
        expected: Code::new(14, 0x46a2_8f20_ef51_554d),
    },
    ByteCheck { name: "upload constants", rva: 0x4E3_D460, expected: Code::new(8, 0x9747_9509_2a90_b41c) },
    ByteCheck { name: "bind a write view", rva: 0x202_E7D0, expected: Code::new(6, 0x8f00_ff00_e3b4_d353) },
];
/// `0x15b5c3c`: `mov eax, [rip + 0x5852eea]` (strict), then the title's TLS
/// array load at `0x15b5c42`, which `leonida_loader::tls` rewrites when the
/// image's TLS index is not 0.
const LIGHT_49_TARGET_CHECK: TlsLoadCheck =
    TlsLoadCheck { name: "lighting 0x49 target", rva: LIGHT_B, prefix: Code::new(6, 0x8272_37fd_c35c_402b) };
const LIGHT_3WAY_TARGET_CHECKS: [ByteCheck; 1] =
    [ByteCheck { name: "lighting 0x63ab target", rva: LIGHT_C, expected: Code::new(9, 0xaca9_6dec_d42d_dc6f) }];
/// `0x15b4dd8`: `mov rax, [rip + 0x7a27791]` (`0x08fd_c570`), `cmp qword ptr [rax + 0x248], 0`,
/// `setne dil`, `cmp dword ptr [rax + 0x8], 0`, `setne sil`. The final AND and
/// all three uses of the value `on_light_at_3f` gives A2 are looked at too.
const LIGHT_4WAY_TARGET_CHECKS: [ByteCheck; 5] = [
    ByteCheck {
        name: "lighting dil load",
        rva: 0x15B_4DD8,
        expected: Code::new(27, 0x946f_dab5_ef21_8caf),
    },
    ByteCheck { name: "lighting and dil, sil", rva: 0x15B_4E09, expected: Code::new(3, 0x0418_7f19_a66b_1f4e) },
    ByteCheck { name: "lighting test dil 1", rva: 0x15B_57E8, expected: Code::new(3, 0x01ea_7719_a490_6dfa) },
    ByteCheck { name: "lighting test dil 2", rva: 0x15B_5875, expected: Code::new(3, 0x01ea_7719_a490_6dfa) },
    ByteCheck { name: "lighting test dil 3", rva: 0x15B_59EA, expected: Code::new(3, 0x01ea_7719_a490_6dfa) },
];

const SITE_P11_58: CallSitePatch = CallSitePatch { name: "p11_at_58", rva: 0x125_8B62, target: 0x36_9A50 };
const SITE_P11_6D: CallSitePatch = CallSitePatch { name: "p11_at_6d", rva: 0x125_90BA, target: 0x36_9A50 };
const P11_FN: usize = 0x125_8AD0;
const P11_BODY: usize = 0x125_8AE0;
const P11_B: usize = 0x125_90B2;
/// The phase's last step before its epilogue: `call 0x200f610`, which ends the
/// pass the second `0x369a80` at `0x125904f` began on this thread. Part A goes
/// there and not behind it, or its thread's next phase would find that pass open.
const P11_END: usize = 0x125_9370;
/// The scene colour's write view; what notes a use of a texture; and how many
/// textures the title has.
const SCENE_COLOUR_VIEW: usize = 0x542_5710;
const TRACK_USE: usize = 0x4DB_CE00;
const TEXTURES: usize = 0xA94_3AB8;
const P11_TARGET_CHECKS: [ByteCheck; 9] = [
    ByteCheck { name: "p11 scene colour's write view", rva: SCENE_COLOUR_VIEW, expected: Code::new(8, 0xdf08_1754_fbab_5b7d) },
    ByteCheck { name: "p11 note a use", rva: TRACK_USE, expected: Code::new(12, 0x045a_a609_d2bd_b0de) },
    // The title's own statement in B, whose arguments `track_scene_colour` gives.
    ByteCheck { name: "p11 scene colour's use", rva: 0x125_9248, expected: Code::new(77, 0xec36_8cc1_92a8_2395) },
    ByteCheck { name: "p11 entry", rva: P11_FN, expected: Code::new(5, 0x0a97_e4ec_9849_6a1f) },
    ByteCheck { name: "p11 body", rva: P11_BODY, expected: Code::new(8, 0x25e7_4468_c0f9_decc) },
    ByteCheck { name: "p11 0x6d target", rva: P11_B, expected: Code::new(8, 0x4cee_661e_b56e_3919) },
    ByteCheck {
        name: "p11 end",
        rva: P11_END,
        expected: Code::new(13, 0xdd5b_8be7_8bc9_bae9),
    },
    // `EndRenderTargets`: clears `byte [rcx + 0x1237c]` from 1 to 0, as `on_p11_at_6d` does.
    ByteCheck {
        name: "p11 end_rt",
        rva: 0x4A_DDF0,
        expected: Code::new(17, 0x6aa7_5157_9da3_2121),
    },
    ByteCheck { name: "set the viewport", rva: 0x500_3EE0, expected: Code::new(8, 0x55c6_45ab_7e27_dd60) },
];

/// Verifies every expected code signature at `base + rva` before any patch is
/// written. Fails closed with a descriptive error on the first mismatch.
///
/// # Safety
/// Every `[base + check.rva .. base + check.rva + check.expected.length()]` range
/// must point to readable mapped memory.
unsafe fn verify_byte_checks(base: usize, checks: &[ByteCheck]) -> Result<(), String> {
    for check in checks {
        // SAFETY: caller guarantees readable mapped memory for this image.
        if unsafe { check.expected.read(base + check.rva) }.is_none() {
            return Err(format!("{} at title+{:#x} is not the code expected", check.name, check.rva));
        }
    }
    Ok(())
}

/// Verifies every 5-byte `E8 rel32` call site at `base + rva` before any hook
/// in the group is installed.
///
/// # Safety
/// Every `[base + site.rva .. base + site.rva + 5]` range must point to
/// readable mapped memory.
unsafe fn verify_call_sites(base: usize, sites: &[CallSitePatch]) -> Result<(), String> {
    for site in sites {
        // SAFETY: caller guarantees readable mapped memory for this image.
        let actual = unsafe { std::slice::from_raw_parts((base + site.rva) as *const u8, 5) };
        if actual != site.expected() {
            return Err(format!("{} at title+{:#x} is not the call of title+{:#x} expected", site.name, site.rva, site.target));
        }
    }
    Ok(())
}

/// A strict prefix followed by one 9-byte `mov rcx, gs:[0x58]`.
#[derive(Clone, Copy)]
struct TlsLoadCheck {
    name: &'static str,
    rva: usize,
    prefix: Code,
}

/// Length of `mov rcx, gs:[0x58]` (`65 48 8B 0C 25 58 00 00 00`).
const TLS_LOAD_LEN: usize = 9;
/// The build's `mov rcx, gs:[0x58]` at `0x15b5c42`.
const TLS_RCX_LOAD: [u8; TLS_LOAD_LEN] = [0x65, 0x48, 0x8B, 0x0C, 0x25, 0x58, 0x00, 0x00, 0x00];
/// What `leonida_loader::tls` leaves after its `call thunks[1]` (`nop4`).
const TLS_LOAD_RELOCATED_TAIL: [u8; 4] = [0x0F, 0x1F, 0x40, 0x00];
/// `lea rcx, [rcx + disp32]` of `leonida_loader::tls`'s thunk for `rcx`.
const TLS_RCX_THUNK_LEA: [u8; 3] = [0x48, 0x8D, 0x89];
/// The `rcx` thunk: `mov rcx, gs:[0x58]` (9) + `lea rcx, [rcx + disp32]` (7) + `ret` (1).
const TLS_RCX_THUNK_LEN: usize = 17;

/// True when `[addr .. addr + len]` lies inside one committed, readable page range.
fn is_readable_range(addr: usize, len: usize) -> bool {
    use windows_sys::Win32::System::Memory as m;
    const READ: u32 = m::PAGE_READONLY
        | m::PAGE_READWRITE
        | m::PAGE_WRITECOPY
        | m::PAGE_EXECUTE_READ
        | m::PAGE_EXECUTE_READWRITE
        | m::PAGE_EXECUTE_WRITECOPY;
    let Some(end) = addr.checked_add(len) else { return false };
    // SAFETY: a plain structure of numbers, filled by the call.
    let mut info: m::MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: asks about the address, reads nothing at it.
    let got = unsafe { m::VirtualQuery(addr as *const _, &mut info, size_of::<m::MEMORY_BASIC_INFORMATION>()) };
    got == size_of::<m::MEMORY_BASIC_INFORMATION>()
        && info.State == m::MEM_COMMIT
        && info.Protect & (m::PAGE_NOACCESS | m::PAGE_GUARD) == 0
        && info.Protect & READ != 0
        && end <= (info.BaseAddress as usize).saturating_add(info.RegionSize)
}

/// True when `bytes` is the exact `rcx` thunk of `leonida_loader::tls`:
/// `mov rcx, gs:[0x58]; lea rcx, [rcx + index*8]; ret` (`index >= 1`).
fn is_tls_rcx_thunk(bytes: &[u8]) -> bool {
    let Ok(bytes) = <&[u8; TLS_RCX_THUNK_LEN]>::try_from(bytes) else { return false };
    let disp = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
    bytes[..TLS_LOAD_LEN] == TLS_RCX_LOAD
        && bytes[TLS_LOAD_LEN..TLS_LOAD_LEN + 3] == TLS_RCX_THUNK_LEA
        && disp != 0
        && disp.is_multiple_of(8)
        && bytes[16] == 0xC3
}

/// True for the build's `mov rcx, gs:[0x58]` or for `leonida_loader::tls`'s
/// `call thunks[rcx]; nop4` pointing to a validated `rcx` TLS thunk.
fn is_tls_rcx_load_at(load_addr: usize, bytes: &[u8]) -> bool {
    let Ok(bytes) = <&[u8; TLS_LOAD_LEN]>::try_from(bytes) else { return false };
    if *bytes == TLS_RCX_LOAD {
        return true;
    }
    if bytes[0] != 0xE8 || bytes[5..] != TLS_LOAD_RELOCATED_TAIL {
        return false;
    }
    let rel = i32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
    if rel == 0 {
        return false;
    }
    let target = load_addr.wrapping_add(5).wrapping_add_signed(rel as isize);
    if !is_readable_range(target, TLS_RCX_THUNK_LEN) {
        return false;
    }
    // SAFETY: `is_readable_range` confirmed the range is committed and readable.
    is_tls_rcx_thunk(unsafe { std::slice::from_raw_parts(target as *const u8, TLS_RCX_THUNK_LEN) })
}

/// Verifies `check.prefix` and the `rcx` TLS array load after it in
/// either of its two forms (see [`is_tls_rcx_load_at`]).
///
/// # Safety
/// `[base + check.rva .. + prefix.len() + 9]` must be readable mapped memory.
unsafe fn verify_tls_load_check(base: usize, check: &TlsLoadCheck) -> Result<(), String> {
    let site_addr = base + check.rva;
    // SAFETY: caller guarantees readable mapped memory for this image.
    let actual = unsafe { std::slice::from_raw_parts(site_addr as *const u8, check.prefix.length() + TLS_LOAD_LEN) };
    let (prefix, load) = actual.split_at(check.prefix.length());
    if !check.prefix.is(prefix) || !is_tls_rcx_load_at(site_addr + check.prefix.length(), load) {
        return Err(format!(
            "{} at title+{:#x} is not the code expected, then mov rcx, gs:[0x58] or a validated TLS thunk call",
            check.name, check.rva,
        ));
    }
    Ok(())
}

/// How a verified 5-byte `E8 rel32` call site is hooked.
#[derive(Clone, Copy, Debug)]
enum SiteHook {
    /// Still a call, now to this function, which stands in for the callee
    /// at this site (same signature) and returns with `ret`.
    Call(usize),
    /// A `jmp` to this stub in place of the call: no return address is
    /// pushed (nor a shadow-stack entry). The stub makes the original call
    /// itself and jumps back to the site + 5, or jumps elsewhere in the
    /// title as a split part's redirect.
    Jump(usize),
}

/// Writes one hook over a verified call site.
///
/// # Safety
/// As [`install_sites`].
unsafe fn place_site(base: usize, site: &CallSitePatch, hook: SiteHook) -> Result<(), leonida_loader::DetourError> {
    let at = base + site.rva;
    match hook {
        // SAFETY: as this function's contract.
        SiteHook::Call(f) => unsafe { leonida_loader::call_site(at, &site.expected(), f) },
        // `replace` writes `jmp rel32` over exactly these five bytes after
        // comparing them: one whole instruction that no branch enters but at
        // its first byte, never run again, which is all it needs. The
        // jumped-to stub replays the call.
        // SAFETY: as this function's contract.
        SiteHook::Jump(f) => unsafe { leonida_loader::replace(at, &site.expected(), f) },
    }
}

/// Puts the original call back over a site placed by [`place_site`].
///
/// # Safety
/// As [`install_sites`]; the site holds what `place_site` wrote.
unsafe fn restore_site(base: usize, site: &CallSitePatch) -> Result<(), leonida_loader::DetourError> {
    let at = base + site.rva;
    // SAFETY: the five bytes `place_site` wrote, in mapped code.
    let now: [u8; 5] = unsafe { std::ptr::read_unaligned(at as *const [u8; 5]) };
    // SAFETY: as this function's contract.
    unsafe { leonida_loader::patch(at, &now, &site.expected()) }
}

/// Places every hook of one feature tier, or none: all its call sites are
/// verified before the first write, and if one cannot be placed (no relay
/// room in reach, protection) those already placed are restored to the
/// title's call. A restore that itself fails is logged: those hooks then
/// stay and pass straight through, as no split role or tier flag of a tier
/// that was not installed is ever set.
///
/// # Safety
/// `base` is the mapped image the sites are for, and no title thread runs yet
/// (hooks go in before the title runs).
unsafe fn install_sites(base: usize, sites: &[(CallSitePatch, SiteHook)]) -> Result<(), String> {
    let checks: Vec<CallSitePatch> = sites.iter().map(|&(site, _)| site).collect();
    // SAFETY: as this function's contract.
    unsafe { verify_call_sites(base, &checks)? };
    for (n, (site, hook)) in sites.iter().enumerate() {
        // SAFETY: verified above; as this function's contract.
        if let Err(e) = unsafe { place_site(base, site, *hook) } {
            for (placed, _) in sites[..n].iter().rev() {
                // SAFETY: placed above by `place_site`.
                if let Err(undo) = unsafe { restore_site(base, placed) } {
                    tracing::error!(
                        "phase split: {} at title+{:#x} could not be restored ({undo}); it stays as a pass-through hook",
                        placed.name,
                        placed.rva,
                    );
                }
            }
            return Err(format!("{} at title+{:#x}: {e}", site.name, site.rva));
        }
    }
    Ok(())
}

/// What `LEONIDA_PHASE_SPLIT` asks: the pieces of the lighting phase, 0 for
/// the whole phase. `1` is the fewest: one seam.
fn pieces(text: Option<&str>) -> u8 {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else { return 0 };
    match text.to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => 0,
        "1" | "on" | "true" | "yes" | "2" => 2,
        "3" => 3,
        "4" => 4,
        _ => {
            tracing::warn!("phase split: LEONIDA_PHASE_SPLIT={text} is not 0, 1 or a count from 2 to 4; the phase stays whole");
            0
        }
    }
}

fn asked() -> u8 {
    static ASKED: OnceLock<u8> = OnceLock::new();
    *ASKED.get_or_init(|| pieces(std::env::var("LEONIDA_PHASE_SPLIT").ok().as_deref()))
}

fn asked_11() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| leonida_core::switch::on("LEONIDA_PHASE_SPLIT_11"))
}

/// `LEONIDA_PHASE_SPLIT_COMPARE=1`: 30 s whole, 30 s split, and so on.
fn compares() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| leonida_core::switch::on("LEONIDA_PHASE_SPLIT_COMPARE"))
}

/// Whether a switch asks for a split: then the recording threads' call that
/// records a task is replaced (`super::longfirst`), which [`begin`] needs.
pub(super) fn wanted() -> bool {
    asked() != 0 || asked_11()
}

// The pieces as phases of the title's list.

#[repr(C, align(64))]
struct RagePhase {
    dep_sem: usize,  // +0x00
    fn_ptr: usize,   // +0x08
    this_ptr: usize, // +0x10
    arg_u32: u32,    // +0x18
    phase_id: u32,   // +0x1C
    _pad: [u64; 4],  // +0x20..+0x40
}

#[repr(transparent)]
struct StaticPhase(UnsafeCell<RagePhase>);

// SAFETY: written by the render thread alone, before the pieces are queued;
// read by the title from then on.
unsafe impl Sync for StaticPhase {}

impl StaticPhase {
    const fn new(phase_id: u32) -> Self {
        Self(UnsafeCell::new(RagePhase { dep_sem: 0, fn_ptr: 0, this_ptr: 0, arg_u32: 0, phase_id, _pad: [0; 4] }))
    }

    #[inline]
    fn addr(&self) -> usize {
        self.0.get() as usize
    }

    /// # Safety
    /// Must only be called on the render thread after `claim_split_set`
    /// succeeded for this phase's group (no worker is executing it and it is
    /// not queued).
    #[inline]
    unsafe fn write(&self, fn_ptr: usize, this_ptr: usize, arg_u32: u32, phase_id: u32) {
        // SAFETY: exclusive render-thread access before the tasks are made.
        let p = unsafe { &mut *self.0.get() };
        p.dep_sem = 0;
        p.fn_ptr = fn_ptr;
        p.this_ptr = this_ptr;
        p.arg_u32 = arg_u32;
        p.phase_id = phase_id;
    }
}

static PART_A2_PHASE: StaticPhase = StaticPhase::new(1);
static PART_B_PHASE: StaticPhase = StaticPhase::new(1);
static PART_C_PHASE: StaticPhase = StaticPhase::new(1);
static P11_B_PHASE: StaticPhase = StaticPhase::new(0x0B);

/// The exact title phase split this frame (Part A / A1 of lighting, Part A of
/// phase 11); 0 when none is pending. Set at injection, taken by the thread
/// that starts it (`take_split_source`), so a second instance of the same
/// phase function runs unsplit.
static LIGHT_SRC_PHASE: AtomicUsize = AtomicUsize::new(0);
static P11_SRC_PHASE: AtomicUsize = AtomicUsize::new(0);
/// Tier of the lighting split set now in flight (2, 3 or 4 ways), set with it.
static LIGHT_TIER: AtomicU8 = AtomicU8::new(0);

/// Parts of the current split set not yet finished ([`Part`]'s end clears
/// each part's bit after its last signal). A new frame splits only once the
/// previous set has fully drained, so the static phases and the sync state
/// are never reused under a running part.
static LIGHT_IN_FLIGHT: AtomicU32 = AtomicU32::new(0);
static P11_IN_FLIGHT: AtomicU32 = AtomicU32::new(0);
/// Parts of the current set a thread has begun.
static LIGHT_BEGUN: AtomicU32 = AtomicU32::new(0);
static P11_BEGUN: AtomicU32 = AtomicU32::new(0);
const LIGHT_PART_A: u32 = 1 << 0;
const LIGHT_PART_A2: u32 = 1 << 1;
const LIGHT_PART_B: u32 = 1 << 2;
const LIGHT_PART_C: u32 = 1 << 3;
const P11_PART_A: u32 = 1 << 0;
const P11_PART_B: u32 = 1 << 1;
static LIGHT_UNDRAINED_SKIPS: AtomicU64 = AtomicU64::new(0);
static P11_UNDRAINED_SKIPS: AtomicU64 = AtomicU64::new(0);

/// Marks the parts in `mask` in flight if the previous set has drained;
/// false (and nothing changed) while any part of it still runs or is queued.
#[inline]
fn claim_split_set(in_flight: &AtomicU32, mask: u32) -> bool {
    in_flight.compare_exchange(0, mask, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

/// Marks one part finished. Idempotent.
#[inline]
fn release_split_part(in_flight: &AtomicU32, part: u32) {
    in_flight.fetch_and(!part, Ordering::Release);
}

/// Takes the frame's split source if `phase` is that exact instance: true at
/// most once per injection, never for another instance of the same function.
#[inline]
fn take_split_source(src: &AtomicUsize, phase: usize) -> bool {
    phase != 0 && src.compare_exchange(phase, 0, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

/// Logs (rate-limited) a frame that stayed unsplit because the previous
/// split set had not drained.
fn note_undrained(group: &str, skips: &AtomicU64, in_flight: &AtomicU32) {
    let n = skips.fetch_add(1, Ordering::Relaxed) + 1;
    if n == 1 || (n >= 64 && n.is_power_of_two()) {
        tracing::warn!(
            "phase split: {group}: the pieces of the frame before are not done (in flight {:#x}); the phase stays whole this frame \
             ({n} times so far)",
            in_flight.load(Ordering::Acquire),
        );
    }
}

static SPLIT_INSTALLED: AtomicBool = AtomicBool::new(false);
static SPLIT_3WAY_INSTALLED: AtomicBool = AtomicBool::new(false);
static SPLIT_4WAY_INSTALLED: AtomicBool = AtomicBool::new(false);
static P11_SPLIT_INSTALLED: AtomicBool = AtomicBool::new(false);

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The title's image is at [`BASE`] (a test puts other things there).
static PLACED: AtomicBool = AtomicBool::new(false);
static ORIG_FREE_PHASE: AtomicUsize = AtomicUsize::new(0);
static TITLE_TLS_INDEX: AtomicUsize = AtomicUsize::new(0);
static LIGHT_MARKER_TARGET: AtomicUsize = AtomicUsize::new(0);
static LIGHT_SET_VP_TARGET: AtomicUsize = AtomicUsize::new(0);
static LIGHT_5120_TARGET: AtomicUsize = AtomicUsize::new(0);
static LIGHT_63B4_TARGET: AtomicUsize = AtomicUsize::new(0);
// Where each jumped-to split stub resumes the title after it has made the
// call it stands in for (the patched call site + 5).
static LIGHT_3F_RESUME: AtomicUsize = AtomicUsize::new(0);
static LIGHT_5120_RESUME: AtomicUsize = AtomicUsize::new(0);
static LIGHT_49_RESUME: AtomicUsize = AtomicUsize::new(0);
static LIGHT_63B4_RESUME: AtomicUsize = AtomicUsize::new(0);
static P11_58_RESUME: AtomicUsize = AtomicUsize::new(0);
static P11_6D_RESUME: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// 0 = normal/unsplit, 1 = Part A / A1, 2 = Part B, 3 = Part C, 4 = Part A2 (4-way)
    static TLS_LIGHT_ROLE: Cell<u8> = const { Cell::new(0) };
    /// The frame whose pieces this thread's part belongs to.
    static TLS_EPOCH: Cell<u64> = const { Cell::new(0) };
    /// Tier (2, 3 or 4 ways) of the split set this thread's part belongs to,
    /// fixed when the part starts so it never depends on frame-global flags.
    static TLS_LIGHT_TIER: Cell<u8> = const { Cell::new(0) };
    /// 0 = normal/unsplit, 1 = P11 Part A (0x58..0x6c), 2 = P11 Part B (0x6d..0x6f)
    static TLS_P11_ROLE: Cell<u8> = const { Cell::new(0) };
    /// Microseconds this part waited for another.
    static TLS_BLOCKED_US: Cell<u64> = const { Cell::new(0) };
    /// The blocks whose function this part ran because a later piece was the
    /// first to bind them ([`block_bound`]).
    static TLS_REPLAYED: Cell<u64> = const { Cell::new(0) };
}

pub(super) fn now_us() -> u64 {
    static T0: OnceLock<std::time::Instant> = OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64
}

fn read_tls_base() -> usize {
    let table: *const usize;
    // SAFETY: the thread's TLS array, and the title's block in it, which the
    // loader made for every thread.
    unsafe {
        std::arch::asm!("mov {}, gs:[0x58]", out(reg) table, options(nostack, readonly, preserves_flags));
        *table.add(TITLE_TLS_INDEX.load(Ordering::Relaxed))
    }
}

/// How far the pieces of a frame are. The flags have a copy outside the lock,
/// for who does not have to wait.
struct Turns {
    /// The frame, and its flags.
    now: Mutex<(u64, u32)>,
    changed: Condvar,
    epoch: AtomicU64,
    flags: AtomicU32,
}

impl Turns {
    /// A is at mark 47.
    const PASSED_46: u32 = 1;
    /// A wrote what C reads, and read for the last time what C writes. Phase
    /// 11: what its first piece waited for is there.
    const PASSED: u32 = 2;
    const A_DONE: u32 = 4;
    const B_DONE: u32 = 8;
    /// The first of four pieces has left the title.
    const A1_DONE: u32 = 16;
    const ALL: u32 = 31;

    const fn new() -> Self {
        Self { now: Mutex::new((0, Self::ALL)), changed: Condvar::new(), epoch: AtomicU64::new(0), flags: AtomicU32::new(Self::ALL) }
    }

    /// A new frame's pieces begin, with `flags` signalled.
    fn reset(&self, flags: u32) {
        let mut now = self.now.lock().unwrap_or_else(|e| e.into_inner());
        *now = (now.0.wrapping_add(1), flags);
        self.epoch.store(now.0, Ordering::Release);
        self.flags.store(flags, Ordering::Release);
        // A waiter of an older epoch (none once the set has drained) must see it.
        self.changed.notify_all();
    }

    fn signal(&self, flags: u32) {
        if self.flags.load(Ordering::Acquire) & flags == flags {
            return;
        }
        self.now.lock().unwrap_or_else(|e| e.into_inner()).1 |= flags;
        self.flags.fetch_or(flags, Ordering::AcqRel);
        self.changed.notify_all();
    }

    /// A is past what C writes: the signal before it stands too.
    fn passed(&self) {
        self.signal(Self::PASSED_46 | Self::PASSED);
    }

    fn a_done(&self) {
        self.signal(Self::PASSED_46 | Self::PASSED | Self::A_DONE);
    }

    /// Waits until all of `flags` are signalled in frame `epoch`, and counts
    /// the wait as no work of the part's.
    fn wait(&self, epoch: u64, flags: u32) {
        if self.flags.load(Ordering::Acquire) & flags == flags {
            return;
        }
        let start = now_us();
        let mut now = self.now.lock().unwrap_or_else(|e| e.into_inner());
        while now.0 == epoch && now.1 & flags != flags {
            now = self.changed.wait(now).unwrap_or_else(|e| e.into_inner());
        }
        drop(now);
        TLS_BLOCKED_US.set(TLS_BLOCKED_US.get().saturating_add(now_us().saturating_sub(start)));
    }
}

static LIGHT_SYNC: Turns = Turns::new();
static P11_SYNC: Turns = Turns::new();

// The counts behind [`report`].
/// By piece: A (A1), A2, B, C of lighting, A, B of phase 11.
static PIECE_US: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
static PIECE_WAIT_US: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
/// The end of the lighting phase, in microseconds behind the start of the
/// render phases: this frame's latest piece; then the sum and the count of
/// the split frames, and of the whole ones.
static RUN_AT_US: AtomicU64 = AtomicU64::new(0);
static LIGHT_END_US: AtomicU64 = AtomicU64::new(0);
static ENDS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Frames kept whole: learning or compared, the nested scene, the list or the
/// pieces not as expected.
static KEPT: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static REPLAYED: AtomicU64 = AtomicU64::new(0);
// A later piece can lack its barrier for exactly one of these reasons.
static NO_LIST: AtomicU64 = AtomicU64::new(0);
static NO_CONTEXT: AtomicU64 = AtomicU64::new(0);
static P11_NO_LIST: AtomicU64 = AtomicU64::new(0);
static P11_NO_CONTEXT: AtomicU64 = AtomicU64::new(0);
static SPLIT_11: AtomicU64 = AtomicU64::new(0);

static PART_A2_CALLS: AtomicU64 = AtomicU64::new(0);
static PART_B_CALLS: AtomicU64 = AtomicU64::new(0);
static PART_C_CALLS: AtomicU64 = AtomicU64::new(0);
static P11_B_CALLS: AtomicU64 = AtomicU64::new(0);

fn call_body(body: usize, this_ptr: usize, arg_u32: u32) -> u64 {
    // SAFETY: the byte-verified start of the phase's function.
    let body: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(BASE.load(Ordering::Relaxed) + body) };
    body(this_ptr, arg_u32)
}

// The injected phases' functions: the phase's own body, so that its prologue
// runs on the piece's thread; the stub at mark 3F (58) then goes on where the
// piece begins. Each counts in a word of its own, or the linker would make one
// function of them.
#[inline(never)]
extern "system" fn lighting_part_a2_entry(this_ptr: usize, arg_u32: u32) -> u64 {
    PART_A2_CALLS.fetch_add(1, Ordering::Relaxed);
    call_body(LIGHT_BODY, this_ptr, arg_u32)
}

#[inline(never)]
extern "system" fn lighting_part_b_entry(this_ptr: usize, arg_u32: u32) -> u64 {
    PART_B_CALLS.fetch_add(1, Ordering::Relaxed);
    call_body(LIGHT_BODY, this_ptr, arg_u32)
}

#[inline(never)]
extern "system" fn lighting_part_c_entry(this_ptr: usize, arg_u32: u32) -> u64 {
    PART_C_CALLS.fetch_add(1, Ordering::Relaxed);
    call_body(LIGHT_BODY, this_ptr, arg_u32)
}

#[inline(never)]
extern "system" fn p11_part_b_entry(this_ptr: usize, arg_u32: u32) -> u64 {
    P11_B_CALLS.fetch_add(1, Ordering::Relaxed);
    call_body(P11_BODY, this_ptr, arg_u32)
}

/// In place of `0x4ea5b20(list, phase)`, which gives a recorded phase back to
/// the list's pool: ours never enter it, but the thread's word is cleared as
/// the title does.
extern "system" fn safe_free_phase(list: usize, phase: usize) -> u64 {
    if [&PART_A2_PHASE, &PART_B_PHASE, &PART_C_PHASE, &P11_B_PHASE].iter().any(|p| p.addr() == phase) {
        // SAFETY: matches byte-verified `0x4ea5b43: mov qword ptr [rax + 0x10e8], 0`.
        unsafe { *((read_tls_base() + 0x10E8) as *mut usize) = 0 };
        return 0;
    }
    // SAFETY: the address the detour stored, of the function's moved start.
    let orig: extern "system" fn(usize, usize) -> u64 = unsafe { std::mem::transmute(ORIG_FREE_PHASE.load(Ordering::Acquire)) };
    orig(list, phase)
}

/// The title's ring of phases to record this frame: 128 places from `+0x50`,
/// the place of the last written (`+0x450`) and of the last taken (`+0x454`),
/// the count (`+0x458`), and for each phase's number whether it is recorded by
/// a task (`[+0x530]`, not `0x80000000`).
struct Ring {
    entries: *mut usize,
    write: *mut u32,
    read: usize,
    count_at: *mut u32,
    count: usize,
}

impl Ring {
    /// The ring of `list` with room for `add` more, if phase `id` is recorded
    /// by a task and the ring is as the title leaves it.
    ///
    /// # Safety
    /// `list` is the title's list of phases, on the render thread, before it
    /// takes the first.
    unsafe fn of(list: usize, id: u32, add: usize) -> Option<Self> {
        if list == 0 {
            return None;
        }
        // SAFETY: by contract.
        unsafe {
            let write = (list + 0x450) as *mut u32;
            let read = *((list + 0x454) as *const u32) as usize;
            let count_at = (list + 0x458) as *mut u32;
            let count = count_at.read() as usize;
            if count < 4 || count + add > 121 || (read + count) % 128 != write.read() as usize % 128 {
                return None;
            }
            let flags = *((list + 0x530) as *const usize);
            if flags == 0 || *((flags + id as usize * 4) as *const u32) == 0x8000_0000 {
                return None;
            }
            Some(Self { entries: (list + 0x50) as *mut usize, write, read, count_at, count })
        }
    }

    fn place(&self, j: usize) -> *mut usize {
        // SAFETY: one of the ring's 128 places.
        unsafe { self.entries.add((self.read + 1 + j) % 128) }
    }

    /// The first phase with this function and number: its place and address.
    fn find(&self, function: usize, id: u32) -> Option<(usize, usize)> {
        (0..self.count).find_map(|j| {
            // SAFETY: an entry is a null or a live phase.
            unsafe {
                let phase = self.place(j).read();
                (phase != 0 && ((phase + 0x08) as *const usize).read() == function && ((phase + 0x1C) as *const u32).read() == id)
                    .then_some((j, phase))
            }
        })
    }

    /// Puts `made` behind entry `j`; the rest keep their order.
    fn insert_behind(self, j: usize, made: &[usize]) {
        // SAFETY: the ring's own words; there is room (`of`).
        unsafe {
            for k in (j + 1..self.count).rev() {
                self.place(k + made.len()).write(self.place(k).read());
            }
            for (n, &phase) in made.iter().enumerate() {
                self.place(j + 1 + n).write(phase);
            }
            self.write.write((self.write.read() as usize + made.len()) as u32 % 128);
            self.count_at.write((self.count + made.len()) as u32);
        }
    }
}

/// Puts the pieces of the lighting phase behind it in the title's list, as
/// many as `tier` says. False if the phase stays whole.
fn inject_lighting_split(list: usize, base: usize, tier: u8) -> bool {
    // SAFETY: called by the render thread at the start of `run_phases(list)`,
    // before it takes a phase from the ring.
    unsafe {
        let Some(ring) = Ring::of(list, 1, usize::from(tier) - 1) else { return false };
        let Some((at, src)) = ring.find(base + LIGHT_FN, 1) else { return false };
        // One that waits for something is not the phase this is written for.
        if (src as *const usize).read() != 0 {
            return false;
        }
        // The previous frame's parts must have finished before the static
        // phases and the sync state are reused; otherwise this frame runs unsplit.
        let mask = LIGHT_PART_A
            | LIGHT_PART_B
            | if tier >= 3 { LIGHT_PART_C } else { 0 }
            | if tier == 4 { LIGHT_PART_A2 } else { 0 };
        if !claim_split_set(&LIGHT_IN_FLIGHT, mask) {
            note_undrained("lighting", &LIGHT_UNDRAINED_SKIPS, &LIGHT_IN_FLIGHT);
            return false;
        }
        let this = ((src + 0x10) as *const usize).read();
        let arg = ((src + 0x18) as *const u32).read();
        LIGHT_TIER.store(tier, Ordering::Relaxed);
        LIGHT_BEGUN.store(0, Ordering::Relaxed);
        LIGHT_SYNC.reset(0);
        // Only this exact instance becomes Part A (`classify_exec_phase`).
        LIGHT_SRC_PHASE.store(src, Ordering::Release);
        let mut made = Vec::with_capacity(3);
        let mut add = |phase: &StaticPhase, entry: usize| {
            phase.write(entry, this, arg, 1);
            made.push(phase.addr());
        };
        if tier == 4 {
            add(&PART_A2_PHASE, lighting_part_a2_entry as *const () as usize);
        }
        add(&PART_B_PHASE, lighting_part_b_entry as *const () as usize);
        if tier >= 3 {
            add(&PART_C_PHASE, lighting_part_c_entry as *const () as usize);
        }
        ring.insert_behind(at, &made);
    }
    true
}

/// Puts the second piece of phase 11 behind it. When the phase waits for a
/// semaphore, Part A keeps it and says so when it is past it ([`begin`]); Part
/// B waits for that unless the semaphore was released already.
fn inject_p11_split(list: usize, base: usize) -> bool {
    // SAFETY: called by the render thread at the start of `run_phases(list)`.
    unsafe {
        let Some(ring) = Ring::of(list, 0x0B, 1) else { return false };
        let Some((at, src)) = ring.find(base + P11_FN, 0x0B) else { return false };
        // As for lighting: unsplit while a part of the frame before runs.
        if !claim_split_set(&P11_IN_FLIGHT, P11_PART_A | P11_PART_B) {
            note_undrained("phase 11", &P11_UNDRAINED_SKIPS, &P11_IN_FLIGHT);
            return false;
        }
        let sem = (src as *const usize).read();
        let ready = sem == 0 || (*(sem as *const AtomicI32)).load(Ordering::Acquire) < 0;
        P11_BEGUN.store(0, Ordering::Relaxed);
        P11_SYNC.reset(if ready { Turns::PASSED_46 | Turns::PASSED } else { 0 });
        P11_SRC_PHASE.store(src, Ordering::Release);
        let this = ((src + 0x10) as *const usize).read();
        let arg = ((src + 0x18) as *const u32).read();
        P11_B_PHASE.write(p11_part_b_entry as *const () as usize, this, arg, 0x0B);
        ring.insert_behind(at, &[P11_B_PHASE.addr()]);
    }
    true
}

/// Whether the title draws its nested scene in this frame's lighting
/// (`title+0xfe46e0`, by the same records it looks at): while it does, it
/// clears a word of its own that the later pieces read.
///
/// # Safety
/// `base` is the image the places are of, on the title's render thread.
unsafe fn nested_scene(base: usize) -> bool {
    // SAFETY: by contract; the title reads the same two words.
    unsafe {
        let index = ((base + 0x852_7A90) as *const i32).read_volatile() ^ 1;
        if !(0..=1).contains(&index) {
            return true;
        }
        ((base + 0x84D_C9C0 + 0x61B0 + index as usize * 0x3360) as *const u8).read_volatile() & 1 != 0
    }
}

/// The render thread begins a frame's render phases over `list`.
pub(super) fn run_started(list: usize) {
    let lighting = SPLIT_INSTALLED.load(Ordering::Acquire);
    let p11 = P11_SPLIT_INSTALLED.load(Ordering::Acquire);
    if !lighting && !p11 {
        return;
    }
    let base = BASE.load(Ordering::Relaxed);
    let now = now_us();
    RUN_AT_US.store(now, Ordering::Relaxed);
    LIGHT_END_US.store(0, Ordering::Relaxed);
    for by in &BLOCK_BY {
        by.store(0, Ordering::Relaxed);
    }
    let whole_turn = compares() && (now / 30_000_000).is_multiple_of(2);
    if lighting {
        let tier = match asked() {
            4 if SPLIT_4WAY_INSTALLED.load(Ordering::Acquire) => 4,
            3 | 4 if SPLIT_3WAY_INSTALLED.load(Ordering::Acquire) => 3,
            _ => 2,
        };
        // SAFETY (the nested scene): the build's image, on its render thread.
        let kept = if whole_turn || !names::LIGHT.may_split() {
            Some(0)
        } else if unsafe { nested_scene(base) } {
            Some(1)
        } else {
            (!inject_lighting_split(list, base, tier)).then_some(2)
        };
        if let Some(why) = kept {
            KEPT[why].fetch_add(1, Ordering::Relaxed);
        }
    }
    if p11 && !whole_turn && names::P11.may_split() && inject_p11_split(list, base) {
        SPLIT_11.fetch_add(1, Ordering::Relaxed);
    }
}

/// The render phases were recorded and submitted.
pub(super) fn run_ended() {
    if !SPLIT_INSTALLED.load(Ordering::Acquire) && !P11_SPLIT_INSTALLED.load(Ordering::Acquire) {
        return;
    }
    let end = LIGHT_END_US.load(Ordering::Relaxed);
    if end != 0 {
        let whole = LIGHT_BEGUN.swap(0, Ordering::Relaxed) == 0;
        let at = usize::from(whole) * 2;
        ENDS[at].fetch_add(end, Ordering::Relaxed);
        ENDS[at + 1].fetch_add(1, Ordering::Relaxed);
    }
    names::LIGHT.frame_ended("lighting");
    names::P11.frame_ended("phase 11");
    report();
}

/// What a thread is about to record.
/// `light`: 0 = other, 1 = Part A / A1, 2 = Part B, 3 = Part C, 4 = lighting unsplit, 5 = Part A2 (4-way).
/// `p11`:   0 = other, 1 = P11 Part A, 2 = P11 Part B, 3 = P11 unsplit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ExecKind {
    light: u8,
    p11: u8,
}

/// Classifies the phase a worker is about to run: the injected parts by
/// their static address, and Part A of either split only for the exact
/// instance injected this frame (taken here, so at most once). Any other
/// instance of the same phase function runs unsplit: it neither skips its
/// second half nor signals the split's waiters.
fn classify_exec_phase(phase: usize, fn_rva: usize) -> ExecKind {
    let mut kind = ExecKind::default();
    if phase == PART_A2_PHASE.addr() {
        kind.light = 5;
    } else if phase == PART_B_PHASE.addr() {
        kind.light = 2;
    } else if phase == PART_C_PHASE.addr() {
        kind.light = 3;
    } else if phase == P11_B_PHASE.addr() {
        kind.p11 = 2;
    } else if take_split_source(&LIGHT_SRC_PHASE, phase) {
        kind.light = 1;
    } else if take_split_source(&P11_SRC_PHASE, phase) {
        kind.p11 = 1;
    } else if fn_rva == LIGHT_FN {
        kind.light = 4;
    } else if fn_rva == P11_FN {
        kind.p11 = 3;
    }
    kind
}

/// The `LIGHT_IN_FLIGHT` / `P11_IN_FLIGHT` bit of a split part (0 if none).
fn split_part_bits(kind: ExecKind) -> (u32, u32) {
    let light = match kind.light {
        1 => LIGHT_PART_A,
        2 => LIGHT_PART_B,
        3 => LIGHT_PART_C,
        5 => LIGHT_PART_A2,
        _ => 0,
    };
    let p11 = match kind.p11 {
        1 => P11_PART_A,
        2 => P11_PART_B,
        _ => 0,
    };
    (light, p11)
}

/// Whether the phase with function `function` is a piece that waits for one no
/// thread has begun: it is not started ahead of its turn (`super::longfirst`),
/// or a thread would stand in it until another takes the piece it waits for.
pub(super) fn behind(function: usize) -> bool {
    let not_begun = |set: &AtomicU32, parts: u32| set.load(Ordering::Acquire) & parts != parts;
    let is = |entry: extern "system" fn(usize, u32) -> u64| function == entry as *const () as usize;
    if is(lighting_part_b_entry) || is(lighting_part_c_entry) {
        let four = LIGHT_TIER.load(Ordering::Relaxed) == 4;
        not_begun(&LIGHT_BEGUN, LIGHT_PART_A | if four { LIGHT_PART_A2 } else { 0 })
    } else if is(lighting_part_a2_entry) {
        not_begun(&LIGHT_BEGUN, LIGHT_PART_A)
    } else if is(p11_part_b_entry) {
        not_begun(&P11_BEGUN, P11_PART_A)
    } else {
        false
    }
}

/// Held by every test that uses the state of the pieces: it is the process's.
#[cfg(test)]
pub(super) fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The function of a later piece of lighting, the first begun or not, for
/// `super::longfirst`'s tests.
#[cfg(test)]
pub(super) fn a_later_piece(first_begun: bool) -> usize {
    LIGHT_TIER.store(2, Ordering::Relaxed);
    LIGHT_BEGUN.store(if first_begun { LIGHT_PART_A } else { 0 }, Ordering::Release);
    lighting_part_b_entry as *const () as usize
}

/// A part, or a whole phase of those that are split, being recorded by this
/// thread until it is dropped, however it ends.
pub(super) struct Part {
    kind: ExecKind,
    tier: u8,
    began: u64,
    /// What it had waited when [`begin`] gave it out.
    waited: u64,
}

impl Part {
    /// Microseconds this part waited for another since [`begin`]: no work of its
    /// own, or a waiting piece would look longer than the one it waits for and be
    /// started ahead of it.
    pub(super) fn blocked_us(&self) -> u32 {
        TLS_BLOCKED_US.get().saturating_sub(self.waited).min(u64::from(u32::MAX)) as u32
    }
}

/// This thread records `phase`, whose function is at `fn_rva` in the title;
/// what the phase waits for is there. `None` for a phase that is never split.
pub(super) fn begin(phase: usize, fn_rva: usize) -> Option<Part> {
    if !SPLIT_INSTALLED.load(Ordering::Acquire) && !P11_SPLIT_INSTALLED.load(Ordering::Acquire) {
        return None;
    }
    let kind = classify_exec_phase(phase, fn_rva);
    if kind == ExecKind::default() {
        return None;
    }
    let (light_part, p11_part) = split_part_bits(kind);
    // The tier of the set this part belongs to, fixed when the set was injected.
    let tier = if light_part != 0 { LIGHT_TIER.load(Ordering::Acquire) } else { 0 };
    TLS_BLOCKED_US.set(0);
    TLS_REPLAYED.set(0);
    let mut part = Part { kind, tier, began: now_us(), waited: 0 };
    if kind.light != 0 {
        TLS_LIGHT_ROLE.set(match kind.light {
            5 => 4,
            4 => 0,
            role => role,
        });
        TLS_LIGHT_TIER.set(tier);
        TLS_EPOCH.set(LIGHT_SYNC.epoch.load(Ordering::Acquire));
        LIGHT_BEGUN.fetch_or(light_part, Ordering::AcqRel);
    } else {
        TLS_EPOCH.set(P11_SYNC.epoch.load(Ordering::Acquire));
        TLS_P11_ROLE.set(if p11_part != 0 { kind.p11 } else { 0 });
        P11_BEGUN.fetch_or(p11_part, Ordering::AcqRel);
        match kind.p11 {
            // The thread waited for the phase's semaphore before it came here.
            1 => P11_SYNC.passed(),
            2 => P11_SYNC.wait(TLS_EPOCH.get(), Turns::PASSED),
            _ => {}
        }
    }
    names::reads(match (kind.light, kind.p11) {
        (4, _) => names::Reads::Whole(0),
        (_, 3) => names::Reads::Whole(1),
        (0, _) => names::Reads::Piece(1),
        _ => names::Reads::Piece(0),
    });
    part.waited = TLS_BLOCKED_US.get();
    Some(part)
}

impl Drop for Part {
    fn drop(&mut self) {
        names::reads(names::Reads::None);
        let (light_part, p11_part) = split_part_bits(self.kind);
        let now = now_us();
        if self.kind.light != 0 {
            // Deadlock-proof safety net: if Part A/A2 or Part B exits by any path, always unblock waiters.
            if (self.kind.light == 1 && self.tier != 4) || self.kind.light == 5 {
                LIGHT_SYNC.a_done();
            } else if self.kind.light == 2 {
                LIGHT_SYNC.signal(Turns::B_DONE);
            } else if self.kind.light == 1 {
                LIGHT_SYNC.signal(Turns::A1_DONE);
            }
            TLS_LIGHT_ROLE.set(0);
            TLS_LIGHT_TIER.set(0);
            LIGHT_END_US.fetch_max(now.saturating_sub(RUN_AT_US.load(Ordering::Relaxed)), Ordering::Relaxed);
        } else {
            if self.kind.p11 == 1 {
                P11_SYNC.passed();
            }
            TLS_P11_ROLE.set(0);
        }
        let piece = match (light_part, p11_part) {
            (LIGHT_PART_A, _) => Some(0),
            (LIGHT_PART_A2, _) => Some(1),
            (LIGHT_PART_B, _) => Some(2),
            (LIGHT_PART_C, _) => Some(3),
            (_, P11_PART_A) => Some(4),
            (_, P11_PART_B) => Some(5),
            _ => None,
        };
        if let Some(piece) = piece {
            PIECE_US[piece].fetch_add(now.saturating_sub(self.began), Ordering::Relaxed);
            PIECE_WAIT_US[piece].fetch_add(TLS_BLOCKED_US.get(), Ordering::Relaxed);
        }
        // Last: every signal of this part is out, so the next frame may
        // reuse the static phases and reset the sync state.
        if light_part != 0 {
            release_split_part(&LIGHT_IN_FLIGHT, light_part);
        }
        if p11_part != 0 {
            release_split_part(&P11_IN_FLIGHT, p11_part);
        }
    }
}

// What a later piece is given at its start.

/// Binds one of the title's fixed constant blocks under its name, as
/// `0x3574440` and `0x1d9c50` do for theirs.
///
/// # Safety
/// `gctx` is the thread's live context, `base` the image the places are of.
unsafe fn bind_static_cbv(base: usize, gctx: usize, id_rva: usize, cbv_rva: usize) {
    // SAFETY: by contract; the slot is inside its array.
    unsafe {
        let id = u32::from(*((base + id_rva) as *const u16));
        let slot = (id >> 2) as usize;
        if id == 0 || slot >= names::CBVS {
            return;
        }
        let cbv = (base + cbv_rva) as u64;
        let cell = (gctx + names::CBV_AT + slot * 8) as *mut u64;
        if cell.read() != cbv {
            cell.write(cbv);
            let dirty = (gctx + 0x20) as *mut u64;
            dirty.write(dirty.read() | (0x1000u64 << (id & 3)));
            let notify: extern "system" fn(usize, u32, u32) = std::mem::transmute(base + 0x4DA_8E20);
            notify(gctx, id, 0);
            *((gctx + 0x70C0 + slot * 2) as *mut u16) = 0;
        }
    }
}

/// The live boolean Part A2 is entered with, as the title works it out at
/// `0x15b4dd8..0x15b4e09`: `[p + 0x248] != 0 && [p + 0x8] != 0`.
///
/// # Safety
/// `ptr_slot` points to the title's pointer at `0x08fd_c570` (or a test's).
unsafe fn read_light_a2_dil(ptr_slot: *const usize) -> usize {
    // SAFETY: by contract.
    unsafe {
        let p = ptr_slot.read();
        if p == 0 {
            return 0;
        }
        let has_248 = *((p + 0x248) as *const u64) != 0;
        let has_8 = *((p + 0x008) as *const u32) != 0;
        usize::from(has_248 && has_8)
    }
}

/// As the title's `EndRenderTargets` (`0x4addf0`): clears `gctx + 0x1237c`
/// from 1 to 0, so that Part A of phase 11 leaves no open render-target state
/// on its thread's context when it goes to the phase's end at mark 6D.
///
/// # Safety
/// `gctx` is 0 or a live context (or a test's memory of 0x1237d bytes).
unsafe fn clear_p11_rt_active_flag(gctx: usize) {
    if gctx == 0 {
        return;
    }
    // SAFETY: by contract.
    unsafe {
        let flag = (gctx + 0x1237C) as *mut u8;
        if flag.read() == 1 {
            flag.write(0);
        }
    }
}

/// The context of this thread's task.
fn context() -> usize {
    // SAFETY: the title's word for it, on a recording thread.
    unsafe { *((read_tls_base() + 0x12A8) as *const usize) }
}

fn note_missing_barrier(lighting: &AtomicU64, p11: &AtomicU64) {
    let count = if TLS_P11_ROLE.get() == 2 {
        p11
    } else {
        lighting
    };
    count.fetch_add(1, Ordering::Relaxed);
}

/// What every piece but the first is given: a barrier behind all before it,
/// and the names the title's passes find bound; `early` for a piece that
/// begins before the title binds the rest itself.
///
/// # Safety
/// On a recording thread behind the phase's prologue, with its context.
/// A test may pass zero for both addresses when the cut is early.
unsafe fn bind_common(base: usize, gctx: usize, early: bool) {
    // SAFETY: the title's functions by their byte-verified addresses; each
    // binds into the thread's context and draws nothing.
    unsafe {
        let call = |rva: usize| {
            let f: extern "system" fn() = std::mem::transmute(base + rva);
            f();
        };
        if gctx != 0 {
            // The context's command list, which the title begins at its first use.
            let list = (gctx + 0x1_27C8) as *const usize;
            if list.read_volatile() == 0 {
                let begin_list: extern "system" fn(usize) = std::mem::transmute(base + 0x18_8430);
                begin_list(gctx + 0x1_2780);
            }
            if !leonida_gpu::order_behind_earlier(list.read_volatile()) {
                note_missing_barrier(&NO_LIST, &P11_NO_LIST);
            }
            let bind_gbuffers: extern "system" fn(usize) = std::mem::transmute(base + 0x50D_0D10);
            bind_gbuffers(gctx);
            bind_static_cbv(base, gctx, 0x876_A790, 0x876_A750);
            bind_static_cbv(base, gctx, 0x876_F2E0, 0x876_F2A0);
        } else {
            note_missing_barrier(&NO_CONTEXT, &P11_NO_CONTEXT);
        }
        if !early {
            call(0x50C_CB70); // depth
            call(0x1D_9C50);
            call(0x1D_9CF0);
            call(0x357_4440);
        }
    }
}

/// The fields of a context's draw state looked at at a cut, by offset and size
/// in bytes: whether transitions are tracked, the blend factor, the sample mask,
/// the stencil value, the depth, blend and raster states' numbers, and whether
/// render targets are open.
const STATE: [(usize, usize); 9] = [
    (0x1_220C, 1),
    (0x1_2310, 8),
    (0x1_2318, 8),
    (0x1_2360, 8),
    (0x1_2368, 4),
    (0x1_236C, 1),
    (0x1_236E, 2),
    (0x1_2378, 2),
    (0x1_237C, 1),
];
/// The thread's word for its viewport, last of what [`state_of`] gives.
const VIEWPORT_AT: usize = 0x12B8;
/// By cut: which of them differed from the phase's start in a whole phase.
static STATE_DIFFERS: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];

thread_local! {
    static AT_START: Cell<[u64; STATE.len() + 1]> = const { Cell::new([0; STATE.len() + 1]) };
}

/// The draw state of the context at `gctx` and the viewport of the thread whose
/// block is at `tls`.
///
/// # Safety
/// Both are live (or a test's memory as long).
unsafe fn state_of(gctx: usize, tls: usize) -> [u64; STATE.len() + 1] {
    let mut out = [0u64; STATE.len() + 1];
    for (value, (at, size)) in out.iter_mut().zip(STATE) {
        // SAFETY: by contract; at most the eight bytes of the value.
        unsafe { std::ptr::copy_nonoverlapping((gctx + at) as *const u8, (&raw mut *value).cast(), size) };
    }
    // SAFETY: by contract.
    out[STATE.len()] = unsafe { ((tls + VIEWPORT_AT) as *const u64).read() };
    out
}

/// The fields that differ, a bit each.
fn differ(a: [u64; STATE.len() + 1], b: [u64; STATE.len() + 1]) -> u32 {
    a.iter().zip(b).enumerate().fold(0, |bits, (i, (a, b))| bits | u32::from(*a != b) << i)
}

/// A whole lighting phase on this thread is at its start (0) or at `cut`.
fn look_at_state(cut: usize) {
    if TLS_LIGHT_ROLE.get() != 0 || !names::reading() {
        return;
    }
    let gctx = context();
    if gctx == 0 {
        return;
    }
    // SAFETY: the thread's live context and block.
    let state = unsafe { state_of(gctx, read_tls_base()) };
    if cut == 0 {
        AT_START.set(state);
    } else {
        STATE_DIFFERS[cut].fetch_or(differ(AT_START.get(), state), Ordering::Relaxed);
    }
}

/// For the 30 s line: where the state at a cut was not that of the start.
fn says_state() -> String {
    let mut out = Vec::new();
    for (cut, name) in [(1, "5120"), (2, "49"), (3, "4E")] {
        let bits = STATE_DIFFERS[cut].load(Ordering::Relaxed);
        for i in (0..=STATE.len()).filter(|i| bits & 1 << i != 0) {
            out.push(STATE.get(i).map_or_else(|| format!("{name}:viewport"), |f| format!("{name}:+{:#x}", f.0)));
        }
    }
    if out.is_empty() { "as at the start".into() } else { format!("not as at the start ({})", out.join(" ")) }
}

/// At mark 3F, behind the prologue. Part A and a whole phase go on (0). For
/// the later pieces: what the passes before them leave for them, the value of
/// `rdi` their first instruction expects, and where they begin.
extern "C" fn on_light_at_3f(this_ptr: usize, out_rdi: *mut usize) -> usize {
    let role = TLS_LIGHT_ROLE.get();
    if role != 2 && role != 3 && role != 4 {
        look_at_state(0);
        return 0;
    }
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: on the piece's recording thread after the prologue set up the
    // thread's words and context; `out_rdi` is the stub's.
    unsafe {
        let tls = read_tls_base();
        let gctx = context();
        // The depth copy (`0x11018c0`) is Part A's, submitted before.
        *((tls + 0x973) as *mut u8) = 1;
        *((tls + 0x974) as *mut u32) = 0;
        if role != 4 {
            // The reflections' words, set in A (`0x15b5723`, `0x15b5728`) and
            // read by B and C.
            *((tls + 0x9A0) as *mut u32) = 0;
            *((tls + 0x9A4) as *mut u8) = 1;
            *((tls + 0x9A5) as *mut u8) = 0;
        }
        bind_common(base, gctx, role == 4);
        // Part A2 (`0x15b5120..0x15b59ea`) tests `dil` worked out in A1
        // three times before `0x15b59ed: mov rdi, rbx`; B and C sit after
        // it and expect `rdi == rbx` (`this_ptr`).
        out_rdi.write(if role == 4 { read_light_a2_dil((base + 0x8FD_C570) as *const usize) } else { this_ptr });
    }
    base + match role {
        4 => LIGHT_A2,
        3 => LIGHT_C,
        _ => LIGHT_B,
    }
}

/// At `0x15b5120`, right after the depth copy with no render target bound: in
/// four pieces Part A1 ends here.
extern "C" fn on_light_at_5120() -> usize {
    names::at_cut(1);
    look_at_state(1);
    if TLS_LIGHT_TIER.get() == 4 && TLS_LIGHT_ROLE.get() == 1 {
        return BASE.load(Ordering::Relaxed) + LIGHT_EPILOG;
    }
    0
}

/// At mark 49: Part A (A2 of four) ends here.
extern "C" fn on_light_at_49() -> usize {
    names::at_cut(2);
    look_at_state(2);
    if !in_part_a() {
        return 0;
    }
    LIGHT_SYNC.a_done();
    BASE.load(Ordering::Relaxed) + LIGHT_EPILOG
}

/// At `0x15b63b4`, before mark 4E: of three and four pieces Part B ends here,
/// and Part C begins once A is past what they share.
extern "C" fn on_light_at_63b4() -> usize {
    names::at_cut(3);
    look_at_state(3);
    if TLS_LIGHT_TIER.get() < 3 {
        return 0;
    }
    match TLS_LIGHT_ROLE.get() {
        2 => {
            LIGHT_SYNC.signal(Turns::B_DONE);
            BASE.load(Ordering::Relaxed) + LIGHT_EPILOG
        }
        3 => {
            // (Begun already: C is behind A1 in the title's list, and is not
            // started ahead of it, [`behind`].)
            let a1 = if TLS_LIGHT_TIER.get() == 4 { Turns::A1_DONE } else { 0 };
            LIGHT_SYNC.wait(TLS_EPOCH.get(), Turns::PASSED | a1);
            // The mirrors' constants are made from what A writes up to mark
            // 46: not at this piece's start, where A may still be writing it.
            // (Source: docs/credits.md.)
            #[cfg(not(test))]
            mirrors_here();
            #[cfg(test)]
            tests::mirrors_here();
            0
        }
        _ => 0,
    }
}

/// The mirrors' constants bound in this thread's context.
#[cfg_attr(test, allow(dead_code))]
fn mirrors_here() {
    let gctx = context();
    if gctx != 0 {
        // SAFETY: on a piece's recording thread, with its live context; the
        // places are the build's, byte-verified.
        unsafe { rebind_mirror_cbvs(BASE.load(Ordering::Relaxed), gctx) };
    }
}

/// At mark 58 of phase 11, behind its prologue: Part B is given what its
/// passes find bound and goes to mark 6D.
extern "C" fn on_p11_at_58(this_ptr: usize) -> usize {
    if TLS_P11_ROLE.get() != 2 {
        return 0;
    }
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: on Part B's thread after the prologue set `r15 = tls+0x12a8`,
    // `rsi` the context and `rdi` `this`; the title's functions by their
    // byte-verified addresses.
    unsafe {
        let index = *((read_tls_base() + 0x1294) as *const u8) as usize;
        let set_vp: extern "system" fn(usize) = std::mem::transmute(base + 0x500_3EE0);
        let bind_g0: extern "system" fn(u32) = std::mem::transmute(base + 0x50C_C3C0);
        bind_common(base, context(), false);
        set_vp(this_ptr + 0x7C0 + index * VIEWPORT_SIZE);
        bind_g0(0);
        let gctx = context();
        if gctx != 0 {
            let view: extern "system" fn() -> usize = std::mem::transmute(base + SCENE_COLOUR_VIEW);
            let track: TrackUse = std::mem::transmute(base + TRACK_USE);
            track_scene_colour(gctx, view(), ((base + TEXTURES) as *const u16).read(), track);
        }
    }
    base + P11_B
}

/// The title's note of a use of a texture on a context's list: the context,
/// whether it is written, the texture, the view's range and the use.
type TrackUse = extern "system" fn(usize, u8, usize, *const u8, u16);

/// States on Part B's list that the scene's colour, whose write view is
/// `view`, is written, as `title+0x1259248..0x1259295` does. The sky's dispatch
/// (`title+0x1185f13`) writes it, and what the title says of that
/// (`title+0x93d998`) is on Part A's list.
///
/// # Safety
/// `gctx` is Part B's live context with its list begun, `view` 0 or a live
/// view, `track` the title's function (or a test's own of each).
unsafe fn track_scene_colour(gctx: usize, view: usize, textures: u16, track: TrackUse) {
    if view == 0 {
        return;
    }
    // SAFETY: by contract; the fields the title reads there.
    unsafe {
        let texture = ((view + 8) as *const usize).read();
        if texture == 0 || ((texture + 0x12) as *const u16).read().wrapping_sub(1) >= textures {
            return;
        }
        let mut range = [0u8; 8];
        std::ptr::copy_nonoverlapping((view + 0x12) as *const u8, range.as_mut_ptr(), 6);
        ((gctx + 0x1_21A4) as *mut u8).write(1);
        track(gctx, 1, texture, range.as_ptr(), 0x105);
    }
}

/// A viewport object's bytes.
const VIEWPORT_SIZE: usize = 0x730;

#[repr(align(64))]
struct Viewport(UnsafeCell<[u8; VIEWPORT_SIZE]>);

// SAFETY: each is one piece's of the frame's set, and a set begins only once
// the one before it has drained ([`claim_split_set`]).
unsafe impl Sync for Viewport {}
static VIEWPORTS: [Viewport; 4] = [const { Viewport(UnsafeCell::new([0; VIEWPORT_SIZE])) }; 4];

/// Where the lighting phase makes its viewport `original` the thread's: a
/// piece's own copy of it, which its passes then write matrices into; 0 for a
/// whole phase, which has the title's.
extern "C" fn on_light_vp(original: usize) -> usize {
    let role = TLS_LIGHT_ROLE.get();
    if original == 0 || !(1..=4).contains(&role) {
        return 0;
    }
    let copy = VIEWPORTS[usize::from(role) - 1].0.get().cast::<u8>();
    // SAFETY: the title's object, which no piece writes, as each has its copy;
    // this piece's own.
    unsafe { std::ptr::copy_nonoverlapping(original as *const u8, copy, VIEWPORT_SIZE) };
    copy as usize
}

/// At mark 6D: Part A of phase 11 closes its render targets and goes to the
/// phase's last step.
extern "C" fn on_p11_at_6d() -> usize {
    names::at_cut(1);
    if TLS_P11_ROLE.get() != 1 {
        return 0;
    }
    // SAFETY: the thread's live context.
    unsafe { clear_p11_rt_active_flag(context()) };
    BASE.load(Ordering::Relaxed) + P11_END
}

fn mark(ctx: usize, id: u32) -> u64 {
    // SAFETY: `LIGHT_MARKER_TARGET` is `0x369a50`, which the sites named.
    let f: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(LIGHT_MARKER_TARGET.load(Ordering::Relaxed)) };
    f(ctx, id)
}

/// Whether this thread records Part A, or the second half of it (A2).
fn in_part_a() -> bool {
    match TLS_LIGHT_ROLE.get() {
        1 => TLS_LIGHT_TIER.get() != 4,
        role => role == 4,
    }
}

/// In place of mark 47's call: Part A wrote what the passes before it write.
extern "system" fn light_at_47(ctx: usize, id: u32) -> u64 {
    if in_part_a() {
        LIGHT_SYNC.signal(Turns::PASSED_46);
    }
    mark(ctx, id)
}

/// In place of `0x15b5a86: call 0x200cb00`, which every path takes: Part A
/// does not read what Part C writes from here on.
extern "system" fn light_at_5a86() -> u64 {
    if in_part_a() {
        LIGHT_SYNC.passed();
    }
    // SAFETY: the function the site named.
    let f: extern "system" fn() -> u64 = unsafe { std::mem::transmute(BASE.load(Ordering::Relaxed) + 0x200_CB00) };
    f()
}

/// In place of `0x15b6207: call 0x3298510`, where the mirrors' pass begins:
/// Part B waits until A is past mark 46, then has the pass's constants.
extern "system" fn light_at_49b(a: usize, b: usize, c: usize, d: usize) -> u64 {
    let part_b = TLS_LIGHT_ROLE.get() == 2;
    if part_b {
        LIGHT_SYNC.wait(TLS_EPOCH.get(), Turns::PASSED_46);
    }
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: the function the site named.
    let f: extern "system" fn(usize, usize, usize, usize) -> u64 = unsafe { std::mem::transmute(base + 0x329_8510) };
    let result = f(a, b, c, d);
    if part_b {
        let gctx = context();
        if gctx != 0 {
            // SAFETY: the title's function, with the thread's live context.
            unsafe {
                let bind_uav: extern "system" fn(usize, u8) = std::mem::transmute(base + 0x202_E7D0);
                bind_uav(gctx, 0);
                rebind_mirror_cbvs(base, gctx);
            }
        }
    }
    result
}

/// In place of mark 4E's call: in two pieces Part B goes on into what C does
/// in three, and waits for A to be done.
extern "system" fn light_at_4e(ctx: usize, id: u32) -> u64 {
    if TLS_LIGHT_ROLE.get() == 2 {
        LIGHT_SYNC.wait(TLS_EPOCH.get(), Turns::A_DONE);
    }
    mark(ctx, id)
}

/// In place of `0x15b6c53: call 0x51297d0`, ahead of the batch renderer, which
/// the mirrors' pass of Part B uses too: Part C waits for both.
extern "system" fn light_at_6c53() -> u64 {
    if TLS_LIGHT_ROLE.get() == 3 {
        LIGHT_SYNC.wait(TLS_EPOCH.get(), Turns::A_DONE | Turns::B_DONE);
    }
    // SAFETY: the function the site named.
    let f: extern "system" fn() -> u64 = unsafe { std::mem::transmute(BASE.load(Ordering::Relaxed) + 0x512_97D0) };
    f()
}

#[repr(C, align(16))]
struct MirrorConstants<T>(T);

fn mirror_flags(value: u32) -> MirrorConstants<[u32; 4]> {
    MirrorConstants([value, 0, 0, 0])
}

/// The second block as `title+0x25e847d` lays it out: five weights, and how
/// much of the frame before is kept, by the frame's time and two time constants.
fn mirror_blend(
    [s0, s1, s2, s3, s6]: [f32; 5],
    dt: f32,
    mut tau: impl FnMut() -> f32,
    expf: impl Fn(f32) -> f32,
) -> MirrorConstants<[f32; 12]> {
    let s4 = expf(-dt / tau());
    let s5 = expf(dt / (tau() * -0.5));
    MirrorConstants([s0, s1, s2, s3, s6, 0.0, 0.0, 0.0, s4, s5, 0.0, 0.0])
}

/// The mirrors' two blocks of constants, which A binds (`title+0x25e83d0`)
/// and the mirrors' pass in B reads: made again in this piece's own memory.
///
/// # Safety
/// `gctx` is the thread's live context; `base` the image the places are of.
unsafe fn rebind_mirror_cbvs(base: usize, gctx: usize) {
    // SAFETY: by contract; the title's functions as `title+0x25e83d0` calls them.
    unsafe {
        let upload: extern "system" fn(usize, u32, *const u8, usize) -> usize = std::mem::transmute(base + 0x4E3_D460);
        let notify: extern "system" fn(usize, u32, usize) = std::mem::transmute(base + 0x4DA_8E20);
        let bind = |id: u16, data: *const u8, len: usize| {
            let at = upload(gctx, u32::from(id), data, len);
            notify(gctx, u32::from(id), at);
            *((gctx + 0x70C0 + usize::from(id >> 2) * 2) as *mut u16) = 0;
        };
        let id = *((base + 0x765_8A00) as *const u16);
        if id != 0 {
            let flags = mirror_flags(*((base + 0x765_8974) as *const u32));
            bind(id, flags.0.as_ptr().cast(), size_of_val(&flags));
        }
        let id = *((base + 0x765_8A02) as *const u16);
        if id != 0 {
            let weights: extern "system" fn() -> *const f32 = std::mem::transmute(base + 0x25E_85C0);
            let tau: extern "system" fn() -> f32 = std::mem::transmute(base + 0x25E_6980);
            let expf: extern "system" fn(f32) -> f32 = std::mem::transmute(base + 0x5F4_0780);
            let dt = *((base + 0xA94_3794) as *const f32);
            let blend = mirror_blend(*weights().cast::<[f32; 5]>(), dt, || tau(), |x| expf(x));
            bind(id, blend.0.as_ptr().cast(), size_of_val(&blend));
        }
    }
}

// The shared tables of the title's global blocks.

/// The title's global blocks.
const BLOCKS: usize = 62;
/// Which piece was the first to bind each block this frame: the phase
/// (`0x10` lighting, `0x20` phase 11) and its place in the phase's order.
static BLOCK_BY: [AtomicU8; BLOCKS] = [const { AtomicU8::new(0) }; BLOCKS];

/// This thread's piece, as [`BLOCK_BY`] has it (0: none).
fn piece_order() -> u8 {
    match (TLS_LIGHT_ROLE.get(), TLS_P11_ROLE.get()) {
        (1, _) => 0x11,
        (4, _) => 0x12,
        (2, _) => 0x13,
        (3, _) => 0x14,
        (_, 1) => 0x21,
        (_, 2) => 0x22,
        _ => 0,
    }
}

/// Whether the piece `me` lost its turn at a block that `by` was first to
/// bind: `by` is a later piece of the same phase.
fn lost_turn(me: u8, by: u8) -> bool {
    me != 0 && by >> 4 == me >> 4 && by & 15 > me & 15
}

/// Whether [`block_bound`] has anything to do on this thread.
pub(crate) fn watches_blocks() -> bool {
    piece_order() != 0 || names::reading()
}

/// Whether this thread's piece binds block `block` for the first time behind a
/// later piece that was the frame's first.
pub(crate) fn lost_block(block: usize) -> bool {
    BLOCK_BY.get(block).is_some_and(|by| lost_turn(piece_order(), by.load(Ordering::Relaxed))) && TLS_REPLAYED.get() & 1 << block == 0
}

/// This thread binds global block `block` into `gctx`, whose table is
/// `written` this frame or not: `original` binds it (and writes it first).
/// The caller holds the lock the tables are written under.
pub(crate) fn block_bound(gctx: usize, block: usize, written: bool, original: impl FnOnce() -> u64) -> u64 {
    let base = BASE.load(Ordering::Relaxed);
    if block >= BLOCKS || base == 0 {
        return original();
    }
    if written {
        if lost_block(block) {
            TLS_REPLAYED.set(TLS_REPLAYED.get() | 1 << block);
            REPLAYED.fetch_add(1, Ordering::Relaxed);
            // SAFETY: the block's function out of the title's table, called as
            // `title+0x4d58f6..0x4d5926` does, on the thread's live context.
            unsafe {
                let bind: extern "system" fn() -> u64 = std::mem::transmute(((base + 0x620_2AF0 + block * 8) as *const usize).read());
                let inside = (gctx + 0x1_220C) as *mut u8;
                inside.write(0);
                bind();
                inside.write(1);
            }
        }
        return original();
    }
    BLOCK_BY[block].store(piece_order(), Ordering::Relaxed);
    let result = original();
    if names::reading() {
        // SAFETY: the title's table objects, as `title+0x4fd29c0` finds one, and
        // the layout it was just filled by (`title+0x4fd29ee`).
        unsafe {
            let current = ((base + 0x765_1188) as *const u32).read() as usize;
            let object = ((base + 0x765_0D90 + block * 16 + current * 8) as *const usize).read();
            if object != 0 {
                names::block_read(gctx, ((object + 8) as *const usize).read() & !3);
            }
        }
    }
    result
}

pub(crate) use names::table_read;

// The six split stubs are entered by a `jmp` written over a title `call`
// (`install_sites`, `SiteHook::Jump`), so no return address is pushed on
// either the stack or a CET shadow stack. Each stub keeps the call's
// integer and float argument registers, asks its Rust helper (a normal
// `call` that returns with `ret`) where to go, and then either jumps into
// the title (a split part's redirect: the stack is exactly as it was at the
// call site) or makes the original call itself, at the call site's stack
// pointer so the callee sees the same frame, and jumps back to the
// instruction after the patched call.
//
// Stack: the title's call site has rsp 16-aligned; four pushes keep it so,
// and `sub rsp, 0x70` reserves the 32-byte shadow space, xmm0..xmm3 and the
// word a helper may write (`rdi` at mark 3F). The helpers' first argument is
// `this`: `rbx` in lighting, `rdi` in phase 11.
macro_rules! split_stub {
    ($name:literal, $this:literal, $on:ident, $target:ident, $resume:ident, $rdi:literal) => {
        std::arch::global_asm!(
            concat!(".globl ", $name),
            concat!($name, ":"),
            "push rcx",
            "push rdx",
            "push r8",
            "push r9",
            "sub rsp, 0x70",
            "movups [rsp + 0x20], xmm0",
            "movups [rsp + 0x30], xmm1",
            "movups [rsp + 0x40], xmm2",
            "movups [rsp + 0x50], xmm3",
            concat!("mov rcx, ", $this),
            "lea rdx, [rsp + 0x60]",
            "call {on}",
            "movups xmm0, [rsp + 0x20]",
            "movups xmm1, [rsp + 0x30]",
            "movups xmm2, [rsp + 0x40]",
            "movups xmm3, [rsp + 0x50]",
            "mov r10, [rsp + 0x60]",
            "add rsp, 0x70",
            "pop r9",
            "pop r8",
            "pop rdx",
            "pop rcx",
            "test rax, rax",
            "jnz 2f",
            "call qword ptr [rip + {target}]",
            "jmp qword ptr [rip + {resume}]",
            "2:",
            $rdi,
            "jmp rax",
            on = sym $on,
            target = sym $target,
            resume = sym $resume,
        );
    };
}
split_stub!("leonida_light_at_3f", "rbx", on_light_at_3f, LIGHT_MARKER_TARGET, LIGHT_3F_RESUME, "mov rdi, r10");
split_stub!("leonida_light_at_5120", "rbx", on_light_at_5120, LIGHT_5120_TARGET, LIGHT_5120_RESUME, "");
split_stub!("leonida_light_at_49", "rbx", on_light_at_49, LIGHT_MARKER_TARGET, LIGHT_49_RESUME, "");
split_stub!("leonida_light_at_63b4", "rbx", on_light_at_63b4, LIGHT_63B4_TARGET, LIGHT_63B4_RESUME, "");
split_stub!("leonida_p11_at_58", "rdi", on_p11_at_58, LIGHT_MARKER_TARGET, P11_58_RESUME, "");
split_stub!("leonida_p11_at_6d", "rdi", on_p11_at_6d, LIGHT_MARKER_TARGET, P11_6D_RESUME, "");

// Called in place of `0x15b4b3a: call 0x5003ee0`. The title has the viewport
// at `[rsp + 0x98]` too, for later (`+ 0xa0` behind the call's return address):
// a piece's copy goes there and to the function it called, which returns to it.
std::arch::global_asm!(
    ".globl leonida_light_vp",
    "leonida_light_vp:",
    "push rcx",
    "sub rsp, 0x20",
    "call {on}",
    "add rsp, 0x20",
    "pop rcx",
    "test rax, rax",
    "jz 2f",
    "mov rcx, rax",
    "mov [rsp + 0xa0], rax",
    "2:",
    "jmp qword ptr [rip + {target}]",
    on = sym on_light_vp,
    target = sym LIGHT_SET_VP_TARGET,
);

unsafe extern "C" {
    fn leonida_light_vp();
    fn leonida_light_at_3f();
    fn leonida_light_at_5120();
    fn leonida_light_at_49();
    fn leonida_light_at_63b4();
    fn leonida_p11_at_58();
    fn leonida_p11_at_6d();
}

/// Every 30 seconds, one line of what was done per frame.
fn report() {
    // The render thread's alone.
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let Ok(mut last) = LAST.try_lock() else { return };
    if last.get_or_insert_with(std::time::Instant::now).elapsed().as_secs() < 30 {
        return;
    }
    *last = Some(std::time::Instant::now());
    let line = report_line();
    tracing::info!("{line}");
}

/// Take one interval independently of the 30-second timer.
fn report_line() -> String {
    let take = |n: &AtomicU64| n.swap(0, Ordering::Relaxed) as f64;
    let [split_us, split, whole_us, whole] = ENDS.each_ref().map(take);
    let [learned, nested, other] = KEPT.each_ref().map(take);
    let p11 = take(&SPLIT_11);
    // Lighting and phase 11 split independently, sometimes in the same frame.
    let split_phases = (split + p11).max(1.0);
    // Keep exact counts alongside the rounded rate, even with phase 11 alone.
    let no_list = NO_LIST.swap(0, Ordering::Relaxed);
    let no_context = NO_CONTEXT.swap(0, Ordering::Relaxed);
    let p11_no_list = P11_NO_LIST.swap(0, Ordering::Relaxed);
    let p11_no_context = P11_NO_CONTEXT.swap(0, Ordering::Relaxed);
    let missing = no_list + no_context + p11_no_list + p11_no_context;
    let us = PIECE_US.each_ref().map(take);
    let waits = PIECE_WAIT_US.each_ref().map(take);
    let ms = |sum: f64, frames: f64| sum / 1000.0 / frames.max(1.0);
    let piece = |name: &str, i: usize, frames: f64| format!("{name} {:.2} ms ({:.2} waiting)", ms(us[i], frames), ms(waits[i], frames));
    let tier = LIGHT_TIER.load(Ordering::Relaxed);
    let mut parts = vec![piece("A", 0, split)];
    if tier == 4 {
        parts.push(piece("A2", 1, split));
    }
    parts.push(piece("B", 2, split));
    if tier >= 3 {
        parts.push(piece("C", 3, split));
    }
    format!(
        "phase split: lighting in {tier} pieces in {split:.0} frames: {}; it ended {:.2} ms into the render phases, whole {:.2} ms in \
         {whole:.0} frames (kept whole: {learned:.0} to learn or compare, {nested:.0} for the nested scene, {other:.0} not as expected); \
         phase 11 in 2 pieces in {p11:.0} frames: {}, {}; per split phase {:.2} shared tables a later piece was first to bind, {:.2} pieces \
         begun without their barrier; names: lighting {}, phase 11 {}; draw state at the cuts: {}\n  \
         missing barriers: total={missing} (lighting: no_context={no_context} list_failures={no_list}; \
         phase 11: no_context={p11_no_context} list_failures={p11_no_list}), expected 0",
        parts.join(", "),
        ms(split_us, split),
        ms(whole_us, whole),
        piece("A", 4, p11),
        piece("B", 5, p11),
        take(&REPLAYED) / split_phases,
        missing as f64 / split_phases,
        names::LIGHT.says(),
        names::P11.says(),
        says_state(),
    )
}

/// Replaces the places of each split asked for in the image at `base`, if all
/// are this build's; without one of them its phase stays whole. Before the
/// title runs, with `frame_run_render_phases` detoured ([`run_started`]) and,
/// if `exec` says so, the recording threads' call of a task replaced
/// ([`begin`]).
pub(super) fn install(s: &Subrender, base: usize, exec: bool) {
    if !wanted() {
        return;
    }
    if let Err(e) = prepare(s, base, exec) {
        tracing::warn!("phase split: {e}; the title's phases stay whole");
        return;
    }
    if asked() != 0 {
        match place_lighting(base, asked()) {
            Ok(tier) => tracing::info!("phase split: lighting in {tier} pieces (LEONIDA_PHASE_SPLIT={})", asked()),
            Err(e) => tracing::warn!("phase split: lighting not placed, it stays whole: {e}"),
        }
    }
    if asked_11() {
        let jump = |f: unsafe extern "C" fn()| SiteHook::Jump(f as *const () as usize);
        // SAFETY: as [`place_lighting`].
        let p11 = unsafe {
            verify_byte_checks(base, &P11_TARGET_CHECKS)
                .and_then(|()| install_sites(base, &[(SITE_P11_58, jump(leonida_p11_at_58)), (SITE_P11_6D, jump(leonida_p11_at_6d))]))
        };
        match p11 {
            Ok(()) => {
                P11_SPLIT_INSTALLED.store(true, Ordering::Release);
                tracing::info!("phase split: phase 11 in 2 pieces (LEONIDA_PHASE_SPLIT_11=1)");
            }
            Err(e) => tracing::warn!("phase split: phase 11 not placed, it stays whole: {e}"),
        }
    }
}

/// What every split needs: the addresses, the functions the pieces call, and
/// the title's freeing of a phase kept off ours.
fn prepare(s: &Subrender, base: usize, exec: bool) -> Result<(), String> {
    if s.run_phases != RUN_PHASES_RVA {
        return Err("no places for this build".into());
    }
    if !exec {
        return Err("the recording threads' call of a task is not replaced".into());
    }
    let index = leonida_loader::title_tls_index().ok_or("the title's TLS index is not known")?;
    // SAFETY: the image of the build the places are of, mapped at `base`,
    // before any title thread runs; `detour` compares the entry.
    unsafe {
        verify_byte_checks(base, &CALLED_CHECKS)?;
        verify_byte_checks(base, &FREE_PHASE_CHECKS)?;
        leonida_loader::detour(base + FREE_PHASE_RVA, &FREE_PHASE_ENTRY, &[], safe_free_phase as *const () as usize, &ORIG_FREE_PHASE)
            .map_err(|e| format!("the freeing of a phase not detoured: {e}"))?;
    }
    TITLE_TLS_INDEX.store(index as usize, Ordering::Release);
    BASE.store(base, Ordering::Release);
    PLACED.store(true, Ordering::Release);
    for (target, rva) in [
        (&LIGHT_MARKER_TARGET, 0x36_9A50),
        (&LIGHT_SET_VP_TARGET, SITE_LIGHT_VP.target),
        (&LIGHT_5120_TARGET, 0x50C_CB70),
        (&LIGHT_63B4_TARGET, 0x52D_22E0),
    ] {
        target.store(base + rva, Ordering::Release);
    }
    for (resume, site) in [
        (&LIGHT_3F_RESUME, SITE_LIGHT_3F),
        (&LIGHT_5120_RESUME, SITE_LIGHT_5120),
        (&LIGHT_49_RESUME, SITE_LIGHT_49),
        (&LIGHT_63B4_RESUME, SITE_LIGHT_63B4),
        (&P11_58_RESUME, SITE_P11_58),
        (&P11_6D_RESUME, SITE_P11_6D),
    ] {
        resume.store(base + site.rva + 5, Ordering::Release);
    }
    Ok(())
}

/// Places the lighting split for up to `tier` pieces (2 -> 3 -> 4). Each tier
/// is verified and placed whole or not at all; a later tier failing leaves
/// the earlier, complete tiers in use. The tier that stands.
fn place_lighting(base: usize, tier: u8) -> Result<u8, String> {
    let call = |f: *const ()| SiteHook::Call(f as usize);
    let jump = |f: unsafe extern "C" fn()| SiteHook::Jump(f as *const () as usize);
    // SAFETY: the image of the build the places are of, mapped at `base`,
    // before any title thread runs.
    unsafe {
        verify_byte_checks(base, &LIGHT_2WAY_TARGET_CHECKS)?;
        verify_tls_load_check(base, &LIGHT_49_TARGET_CHECK)?;
        install_sites(
            base,
            &[
                (SITE_LIGHT_VP, call(leonida_light_vp as *const ())),
                (SITE_LIGHT_3F, jump(leonida_light_at_3f)),
                (SITE_LIGHT_47, call(light_at_47 as *const ())),
                (SITE_LIGHT_49, jump(leonida_light_at_49)),
                (SITE_LIGHT_49B, call(light_at_49b as *const ())),
                (SITE_LIGHT_4E, call(light_at_4e as *const ())),
            ],
        )?;
        SPLIT_INSTALLED.store(true, Ordering::Release);
        if tier < 3 {
            return Ok(2);
        }
        let three = verify_byte_checks(base, &LIGHT_3WAY_TARGET_CHECKS).and_then(|()| {
            install_sites(
                base,
                &[
                    (SITE_LIGHT_5A86, call(light_at_5a86 as *const ())),
                    (SITE_LIGHT_63B4, jump(leonida_light_at_63b4)),
                    (SITE_LIGHT_6C53, call(light_at_6c53 as *const ())),
                ],
            )
        });
        if let Err(e) = three {
            tracing::warn!("phase split: lighting in three pieces not placed ({e}); two");
            return Ok(2);
        }
        SPLIT_3WAY_INSTALLED.store(true, Ordering::Release);
        if tier < 4 {
            return Ok(3);
        }
        let four = verify_byte_checks(base, &LIGHT_4WAY_TARGET_CHECKS)
            .and_then(|()| install_sites(base, &[(SITE_LIGHT_5120, jump(leonida_light_at_5120))]));
        if let Err(e) = four {
            tracing::warn!("phase split: lighting in four pieces not placed ({e}); three");
            return Ok(3);
        }
        SPLIT_4WAY_INSTALLED.store(true, Ordering::Release);
        Ok(4)
    }
}

#[cfg(test)]
mod tests;
