//! `LEONIDA_PHASE_SPLIT` (off): the title's lighting phase is recorded in
//! two to five pieces at the same time, and with `LEONIDA_PHASE_SPLIT_11=1`
//! phase 11 in two.
//!
//! The title records a render phase as one task. Lighting (phase 1, one task
//! of 19 lists) takes 18 to 33 ms of a 35 to 42 ms frame on one recording
//! thread, and the frame waits for it even when it starts first
//! (`super::longfirst`). Phase 11 is the next longest.
//!
//! # How a phase is divided
//!
//! The phase's function is a straight run of passes behind a prologue (the
//! thread's viewport, the pass's number, a few barriers) and an epilogue. A
//! cut lies where no render target is bound, no global block's table is, and no
//! branch crosses:
//!
//! | piece | passes (the title's marks) | of 2 | of 3 | of 4 | of 5 |
//! |---|---|---|---|---|---|
//! | first | prologue, 3F to the shadows ahead of the nested scene | A | A | A | A |
//! | | from `title+0x15b4e75`, the nested scene, 46, the depth copy | A | A | A | A1 |
//! | | from `title+0x15b5120`, 47, 48 | A | A | A2 | A2 |
//! | | 49 to 4B | B | B | B | B |
//! | last | from `title+0x15b63ab`, 4E to 53 | B | C | C | C |
//!
//! The nested scene (`title+0xfe46e0`) is what grows the most in driving: with what
//! is ahead of it the first of four pieces takes 11 to 14 ms there, the others 7 to 9.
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
//! - *The title's own memory.* Read off the code, function by function from
//!   each pass on: the words one pass writes and another uses and that no other
//!   phase touches at the same time. They are three things ([`steps::NEEDS`]),
//!   and the piece that uses them waits for the step that is through with them.
//!   Functions called through pointers are not followed, nor what is reached
//!   through one. (`0x9dd8f64`, which the nested scene of the first piece
//!   clears and by which the shadows' names are chosen, is not among them: it
//!   is 0 when the title starts, and the two places that write it write 0. The
//!   phase was kept whole in every frame with that scene for its sake, seven of
//!   ten in the log of 22 December.)
//! - *The thread's words* at `tls+0x973`, `0x974` and `0x9a0..0x9a5`, set by A
//!   for its thread: set to the same for the later pieces. No other word one
//!   piece leaves is read by a later one.
//! - *What is bound by name.* A context starts every phase with nothing bound,
//!   and a later piece is given what the whole phase has bound there, name by
//!   name as the title reads them, from the piece that bound it ([`names`]).
//! - *The context's draw state* (blend factor, masks, the depth, raster and
//!   blend states, the shared tables bound). A piece begins with what the whole
//!   phase has at its cut ([`names`] too).
//! - *The constants a thread keeps* for its shaders, which passes set value by value
//!   and draws send whole: a piece begins with what the phase left at its cut the last
//!   time ([`constants`]).
//! - *The viewport.* The phase keeps one viewport object, at `this + 0x780`, and
//!   its passes write matrices into it and upload it. Each piece has a copy of
//!   its own ([`on_light_vp`]).
//! - *The scene's colour in phase 11.* The sky writes it in the second piece,
//!   and the title says so before the cut, on A's list: said again on B's
//!   ([`track_scene_colour`]), or the change to a render target behind it
//!   is stated ahead of the sky.
//! - *The shared tables.* The first to bind one of the title's global blocks in
//!   a frame runs the block's function, which binds a set of names into that
//!   context, and fills from it the table all use. A piece waits for the steps
//!   ahead of it that bind the block ([`names::block_turn`]); so C, which binds
//!   block 1 first of all, does not fill it ahead of A1, whose sun shadows were
//!   lit from an empty table then. If a later piece was first all the same (a
//!   step never seen to bind the block before), the earlier one runs the block's
//!   function too ([`block_bound`]), and it is counted.
//! - *Render targets left open.* Phase 11's first piece ends with the flag of
//!   its context cleared, and by the last step of the phase, so that the
//!   thread's pass ends as it began.
//! - *Transient pages and the per-list caches* belong to a task's context; a
//!   piece shares none with another. One task more holds its own pages; the
//!   title's shares for the oldest tasks are as they were.
//!
//! # What makes it worth it
//!
//! - *The pieces go first* ([`rank`]): each weighs what is left of its phase from
//!   its beginning on, so the first starts before all else and the others behind
//!   it, and in a frame that is split all threads but two may run ahead of their
//!   turn (`super::longfirst`).
//! - *No thread stands in a piece that waits.* A piece is not started ahead of
//!   its turn before the ones ahead of it have begun and the steps it needed in
//!   its first moments the frame before are done ([`behind`]).
//!
//! **The whole phase stays**, counted by why ([`Whole`]), in the first
//! [`names::LEARN`] frames, for a while when a piece was given what the whole
//! phase would not have had, when the pieces of the frame before are not done,
//! when the title's list is not as expected, and where async compute is on. If
//! the code at one of the places below is not the build's (its length and hash),
//! nothing is replaced.
//!
//! Every ten seconds a line in the log says how many frames were split and how
//! many not and why, when each piece started, how long it took and waited, and
//! when the phase began and ended, split and whole ([`report`]).
//! `LEONIDA_PHASE_SPLIT_COMPARE=1` has it whole for ten seconds and split for ten,
//! line by line.

use std::cell::{Cell, UnsafeCell};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering, Ordering::Relaxed};
use std::sync::OnceLock;

use leonida_core::title_code::{Code, call_bytes};
use leonida_game::subrender::Subrender;

mod constants;
pub(super) mod found;
mod held;
mod names;
mod steps;

use steps::{Here, PIECES};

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
const SITE_LIGHT_4E70: CallSitePatch = CallSitePatch { name: "light_at_4e70", rva: 0x15B_4E70, target: 0x4FA_7AB0 };
const SITE_LIGHT_5120: CallSitePatch = CallSitePatch { name: "light_at_5120", rva: 0x15B_5120, target: 0x50C_CB70 };
const SITE_LIGHT_49: CallSitePatch = CallSitePatch { name: "light_at_49", rva: 0x15B_5C66, target: 0x36_9A50 };
/// Where the mirrors' pass of the third piece begins, which not every path takes.
const SITE_LIGHT_49B: CallSitePatch = CallSitePatch { name: "light_at_49b", rva: 0x15B_6207, target: 0x329_8510 };
const SITE_LIGHT_63B4: CallSitePatch = CallSitePatch { name: "light_at_63b4", rva: 0x15B_63B4, target: 0x52D_22E0 };

const LIGHT_FN: usize = 0x15B_4AA0;
const LIGHT_BODY: usize = 0x15B_4AB0;
const LIGHT_EPILOG: usize = 0x15B_6D84;
/// Behind the call at [`SITE_LIGHT_4E70`].
const LIGHT_A1: usize = 0x15B_4E75;
const LIGHT_A2: usize = 0x15B_5120;
const LIGHT_B: usize = 0x15B_5C3C;
const LIGHT_C: usize = 0x15B_63AB;

/// The functions of the title's that are called or stood in for, and the places
/// that say where a context keeps what is read and written here.
const CALLED_CHECKS: [ByteCheck; 31] = [
    ByteCheck { name: "mark", rva: 0x36_9A50, expected: Code::new(6, 0x8f01_0f00_e3b4_ee83) },
    ByteCheck { name: "begin the list", rva: 0x18_8430, expected: Code::new(9, 0x1c97_65a5_486c_d103) },
    ByteCheck { name: "note a binding", rva: NOTE_BINDING, expected: Code::new(9, 0xddfa_5418_928a_1ff7) },
    ByteCheck { name: "upload constants", rva: UPLOAD_CONSTANTS, expected: Code::new(8, 0x9747_9509_2a90_b41c) },
    // Its whole body: the memory taken, the copy, the binding, and the two
    // words that say where that memory is for the card and for the processor.
    ByteCheck { name: "upload constants, body", rva: 0x3_78C0, expected: Code::new(108, 0x6995_632a_7549_9cf9) },
    ByteCheck { name: "take upload memory", rva: TAKE_UPLOAD, expected: Code::new(30, 0x5871_6426_4d11_33d9) },
    // Where it is made: its address, its pages, a page's length, and the product.
    ByteCheck { name: "upload memory made", rva: 0x247_AC2A, expected: Code::new(36, 0x1bd5_22d9_11c4_0c52) },
    // What clears the slots by name at every phase's end: the starts of the
    // five arrays (0x40, 0x39c0, 0x5540, 0x6200, 0x70c0).
    ByteCheck { name: "the slots by name", rva: 0x4E8_AA10, expected: Code::new(32, 0xcc65_cdaa_0207_f9bb) },
    // The two fills, by kind of view: the name's length, its slot, and where the
    // view has the address of its descriptor (+0x18, constants +0x38).
    ByteCheck { name: "a table's fill, views read", rva: 0x4D9_F012, expected: Code::new(84, 0xcc5e_5e2c_3da3_eb17) },
    ByteCheck { name: "a table's fill, constants", rva: 0x4D9_F0CE, expected: Code::new(87, 0xbf10_0e99_6d22_b56a) },
    ByteCheck { name: "a table's fill, views written", rva: 0x4D9_F170, expected: Code::new(76, 0x3520_53d4_adad_46de) },
    ByteCheck { name: "a block's fill, views read", rva: 0x4FD_2A10, expected: Code::new(55, 0xf007_8231_ebfc_a4c4) },
    ByteCheck { name: "a block's fill, views written", rva: 0x4FD_2A5B, expected: Code::new(32, 0xd9e8_8c39_1f5e_bcdd) },
    ByteCheck { name: "a block's fill, constants", rva: 0x4FD_2A88, expected: Code::new(54, 0xfd1a_9a33_c215_bad8) },
    // The views a context makes of its own lie in it, at +0x321a0, +0x407a0 and +0x7440.
    ByteCheck { name: "a view of the context's own", rva: 0x4D9_DD15, expected: Code::new(26, 0xc892_e42e_1a34_acff) },
    ByteCheck { name: "a written view of the context's own", rva: 0xA7_1E81, expected: Code::new(17, 0xfed7_c5c7_b207_cfc6) },
    ByteCheck { name: "constants of the context's own", rva: 0x4DA_8E8C, expected: Code::new(69, 0xb7dd_35d7_8128_6c0e) },
    // The shared tables bound (+0x32160), and what says that one changed.
    ByteCheck { name: "a shared table bound", rva: 0x4FA_8620, expected: Code::new(46, 0xf59b_687c_71cb_7e4b) },
    // How the draw state is set (`names::STATE`).
    ByteCheck { name: "the stencil value set", rva: 0x13C_0543, expected: Code::new(41, 0x90f6_af80_6f95_63b6) },
    ByteCheck { name: "the blend state set", rva: 0x13C_06E0, expected: Code::new(51, 0xb0a7_ae5f_b2e1_7a7b) },
    ByteCheck { name: "the depth state set", rva: 0x13C_072D, expected: Code::new(49, 0x4ced_c88e_92e5_a47d) },
    ByteCheck { name: "the raster state set", rva: 0x13C_076B, expected: Code::new(19, 0x6d8d_d9d9_32fd_fd1a) },
    ByteCheck { name: "the blend factor set", rva: 0x13C_078B, expected: Code::new(59, 0xaee6_ce6a_09a1_cf59) },
    ByteCheck { name: "the sample mask set", rva: 0x13C_07D3, expected: Code::new(19, 0x76f1_d25a_fe0b_f59a) },
    ByteCheck { name: "+0x12350 set", rva: 0x15B_6E3E, expected: Code::new(64, 0x3d59_bc50_eef2_7bb6) },
    // How it is applied to a list (`names::state_applied`): a pipeline that is set;
    // else the key of one, the raster, blend and depth state in it; the stencil value;
    // and, whatever the pipeline, the blend state again, for its blend factor.
    ByteCheck { name: "a pipeline applied", rva: 0x3_2645, expected: Code::new(24, 0x31c6_8000_13c8_8ad9) },
    ByteCheck { name: "a pipeline's key", rva: 0x3_26AE, expected: Code::new(88, 0xe4eb_dfdc_18fb_3c45) },
    ByteCheck { name: "the stencil value applied", rva: 0x3_2966, expected: Code::new(12, 0x0fad_c94c_6431_52a3) },
    ByteCheck { name: "the blend factor applied", rva: 0x3_3317, expected: Code::new(65, 0x0084_c866_58ea_0455) },
    // A world matrix set is not the identity (`mov byte ptr [rsi + 0x715], 0`), and the
    // identity is set where that says so, and then says it is (`names::WORLD`).
    ByteCheck { name: "a world matrix set", rva: 0x4E3_D896, expected: Code::new(7, 0xb675_8185_ca67_2c3f) },
    ByteCheck { name: "the identity asked for", rva: 0x35C_DF1B, expected: Code::new(20, 0x7d97_ae05_cf80_18f4) },
];
/// The title's application of a context's draw state to its list, ahead of every
/// draw: `(context, changes)`. And its making of a viewport's composites of its
/// matrices: `(viewport)`.
const APPLY_STATE: (usize, Code) = (0x3_2520, Code::new(8, 0x1d8c_6e68_bc55_19d1));
const MAKE_COMPOSITES: (usize, Code) = (0x4FA_2370, Code::new(9, 0x259c_0d76_14ae_4097));

/// Where two passes load the stencil value of a context to put it back later: the
/// place, whether the register is one of the upper eight, and the registers' byte.
/// They load its low byte alone (`movzx r32, byte ptr [r + 0x12368]`), which is all of
/// any value the title has and not of the mark ([`names::INHERITED`]).
const STENCIL_LOADS: [(usize, bool, u8); 5] =
    [(0x13C_013D, true, 0x80), (0x13C_0909, false, 0x90), (0x13C_092C, false, 0x88), (0x35A_617D, true, 0xA8), (0x35A_6439, true, 0xA8)];

/// The load at one of [`STENCIL_LOADS`], and the same of all four bytes
/// (`mov r32, dword ptr [r + 0x12368]`).
fn stencil_load(upper: bool, registers: u8) -> [Vec<u8>; 2] {
    let at = (names::STENCIL_VALUE_AT as u32).to_le_bytes();
    let load = |opcode: &[u8]| {
        let prefix: &[u8] = if upper { &[0x44] } else { &[] };
        [prefix, opcode, &[registers], &at].concat()
    };
    let (byte, mut whole) = (load(&[0x0F, 0xB6]), load(&[0x8B]));
    whole.resize(byte.len(), 0x90);
    [byte, whole]
}
const NOTE_BINDING: usize = 0x4DA_8E20;
const UPLOAD_CONSTANTS: usize = 0x4E3_D460;
const TAKE_UPLOAD: usize = 0x4D9_F3E0;
/// The title's words for the memory a task's uploads go to: where it is for the
/// card and for the processor, and how long it is.
#[cfg_attr(test, allow(dead_code))]
const UPLOADS: [usize; 3] = [0x75D_F138, 0x75D_F1B8, 0x75D_F1D0];

/// What the title asks for the registers A1 is entered with
/// ([`light_a1_registers`]): the two lowest bits of the frame's word for the nested
/// scene, and whether the pass at `0x15b4e7c` is left out.
const NESTED_SCENE: usize = 0x7C_AD20;
const NESTED_SCENE_2: usize = 0x329_51F0;
const LEAVES_4E7C_OUT: usize = 0x6B_6D50;

const LIGHT_TARGET_CHECKS: [ByteCheck; 19] = [
    // `lea rcx, [rbx + 0x780]; mov [rsp + 0x98], rcx`, ahead of `SITE_LIGHT_VP`.
    ByteCheck { name: "lighting viewport", rva: 0x15B_4B2B, expected: Code::new(15, 0xe843_552c_9a51_0be1) },
    ByteCheck { name: "lighting entry", rva: LIGHT_FN, expected: Code::new(5, 0x0a97_e4ec_9849_6a1f) },
    ByteCheck { name: "lighting body", rva: LIGHT_BODY, expected: Code::new(8, 0x1d8c_6e68_bc55_19d1) },
    ByteCheck { name: "lighting epilog", rva: LIGHT_EPILOG, expected: Code::new(10, 0x8662_0d7d_47ba_9796) },
    // `mov rdi, rbx` (`this`), which B and C are entered behind.
    ByteCheck { name: "lighting rdi", rva: 0x15B_59ED, expected: Code::new(3, 0x4ac1_9f19_ced3_307f) },
    // The thread's words: `mov [rax + 0x9a0], ecx`; `[rax + 0x9a4] = 1`, `[rax + 0x9a5] = 0`.
    ByteCheck { name: "reflections' quality", rva: 0x358_F5C3, expected: Code::new(6, 0xaece_a032_325f_ac97) },
    ByteCheck { name: "reflections' words", rva: 0x359_8F09, expected: Code::new(14, 0x46a2_8f20_ef51_554d) },
    ByteCheck { name: "lighting 0x63ab target", rva: LIGHT_C, expected: Code::new(9, 0xaca9_6dec_d42d_dc6f) },
    // How the title works out `dil`, `sil`, `bpl` and `r14b` from there up to the call at
    // `0x15b4e46`, all they are used for behind A1's entry, and the three it asks.
    ByteCheck { name: "lighting registers of A1", rva: 0x15B_4DD8, expected: Code::new(115, 0xb80b_d381_1a37_b1f7) },
    ByteCheck { name: "lighting 0x4e75 target", rva: LIGHT_A1, expected: Code::new(37, 0x45b5_15f6_5440_aa18) },
    ByteCheck { name: "lighting test bpl", rva: 0x15B_4EC9, expected: Code::new(5, 0x5d13_9c27_ef57_e20f) },
    ByteCheck { name: "a nested scene", rva: NESTED_SCENE, expected: Code::new(10, 0x305b_3420_4fe8_f9a9) },
    ByteCheck { name: "a nested scene, second bit", rva: NESTED_SCENE_2, expected: Code::new(10, 0xd3c4_648d_acc5_dfc3) },
    ByteCheck { name: "what leaves 0x4e7c out", rva: LEAVES_4E7C_OUT, expected: Code::new(49, 0x4287_de7a_9311_0801) },
    // `0x15b4dd8`: `mov rax, [rip + 0x7a27791]` (`0x08fd_c570`), `cmp qword ptr [rax + 0x248], 0`,
    // `setne dil`, `cmp dword ptr [rax + 0x8], 0`, `setne sil`. The final AND and
    // all three uses of the value `on_light_at_3f` gives A2 are looked at too.
    ByteCheck { name: "lighting dil load", rva: 0x15B_4DD8, expected: Code::new(27, 0x946f_dab5_ef21_8caf) },
    ByteCheck { name: "lighting and dil, sil", rva: 0x15B_4E09, expected: Code::new(3, 0x0418_7f19_a66b_1f4e) },
    ByteCheck { name: "lighting test dil 1", rva: 0x15B_57E8, expected: Code::new(3, 0x01ea_7719_a490_6dfa) },
    ByteCheck { name: "lighting test dil 2", rva: 0x15B_5875, expected: Code::new(3, 0x01ea_7719_a490_6dfa) },
    ByteCheck { name: "lighting test dil 3", rva: 0x15B_59EA, expected: Code::new(3, 0x01ea_7719_a490_6dfa) },
];
/// `0x15b5c3c`: `mov eax, [rip + 0x5852eea]` (strict), then the title's TLS
/// array load at `0x15b5c42`, which `leonida_loader::tls` rewrites when the
/// image's TLS index is not 0.
const LIGHT_49_TARGET_CHECK: TlsLoadCheck =
    TlsLoadCheck { name: "lighting 0x49 target", rva: LIGHT_B, prefix: Code::new(6, 0x8272_37fd_c35c_402b) };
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

/// Places every hook of one phase, or none: all its call sites are verified
/// before the first write, and if one cannot be placed (no relay room in
/// reach, protection) those already placed are restored to the title's call.
/// A restore that itself fails is logged: those hooks then stay and pass
/// straight through, as no thread records a piece of a phase not placed.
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
        "5" => 5,
        _ => {
            tracing::warn!("phase split: LEONIDA_PHASE_SPLIT={text} is not 0, 1 or a count from 2 to 5; the phase stays whole");
            0
        }
    }
}

/// The pieces asked of lighting (0) and of phase 11 (1); less than 2: whole.
fn asked(phase: u8) -> u8 {
    static ASKED: OnceLock<[u8; 2]> = OnceLock::new();
    ASKED.get_or_init(|| {
        [pieces(std::env::var("LEONIDA_PHASE_SPLIT").ok().as_deref()), if leonida_core::switch::on("LEONIDA_PHASE_SPLIT_11") { 2 } else { 0 }]
    })[usize::from(phase)]
}

/// `LEONIDA_PHASE_SPLIT_COMPARE=1`: whole for [`LINE_US`], split for as long, and
/// so on.
fn compares() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| leonida_core::switch::on("LEONIDA_PHASE_SPLIT_COMPARE"))
}

/// Whether a switch asks for a split: then the recording threads' call that
/// records a task is replaced (`super::longfirst`), which [`begin`] needs.
pub(super) fn wanted() -> bool {
    asked(0) != 0 || asked(1) != 0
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
    const fn new() -> Self {
        Self(UnsafeCell::new(RagePhase { dep_sem: 0, fn_ptr: 0, this_ptr: 0, arg_u32: 0, phase_id: 0, _pad: [0; 4] }))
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

/// One phase that is split: where it is in the title, and this frame's pieces.
struct Split {
    name: &'static str,
    /// Its function as its records have it, and its number.
    function: usize,
    id: u32,
    /// Its places are replaced, for so many pieces.
    placed: AtomicU8,
    /// The later pieces' records, by piece (the first is the title's own).
    records: [StaticPhase; PIECES],
    /// The exact record of the title's split this frame; 0 when none is pending.
    /// Set when the pieces are put in the list, taken by the thread that starts
    /// it (`take_split_source`), so a second one of the same function runs whole.
    source: AtomicUsize,
    /// The pieces this frame (0: the phase is whole).
    pieces: AtomicU8,
    /// A bit for each piece not yet finished ([`Part`]'s end clears it after its
    /// last signal). A new frame splits only once all have, so the records and
    /// what the pieces share are never reused under one that runs.
    in_flight: AtomicU32,
    /// The pieces a thread has begun.
    begun: AtomicU32,
    /// Microseconds each piece takes, a moving average, without its waits.
    takes: [AtomicU32; PIECES],
    counts: Counts,
}

impl Split {
    const fn new(name: &'static str, function: usize, id: u32) -> Self {
        Self {
            name,
            function,
            id,
            placed: AtomicU8::new(0),
            records: [const { StaticPhase::new() }; PIECES],
            source: AtomicUsize::new(0),
            pieces: AtomicU8::new(0),
            in_flight: AtomicU32::new(0),
            begun: AtomicU32::new(0),
            takes: [const { AtomicU32::new(0) }; PIECES],
            counts: Counts::new(),
        }
    }

    /// The later piece whose record is at `record`.
    fn piece_of(&self, record: usize) -> Option<u8> {
        (1..PIECES).find(|&piece| self.records[piece].addr() == record).map(|piece| piece as u8)
    }
}

static SPLITS: [Split; 2] = [Split::new("lighting", LIGHT_FN, 1), Split::new("phase 11", P11_FN, 0x0B)];

/// Marks the parts in `mask` in flight if the previous set has drained;
/// false (and nothing changed) while any part of it still runs or is queued.
#[inline]
fn claim_split_set(in_flight: &AtomicU32, mask: u32) -> bool {
    in_flight.compare_exchange(0, mask, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

/// Takes the frame's split source if `phase` is that exact instance: true at
/// most once per injection, never for another instance of the same function.
#[inline]
fn take_split_source(src: &AtomicUsize, phase: usize) -> bool {
    phase != 0 && src.compare_exchange(phase, 0, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The title's image is at [`BASE`] (a test puts other things there).
static PLACED: AtomicBool = AtomicBool::new(false);
static ORIG_FREE_PHASE: AtomicUsize = AtomicUsize::new(0);
static ORIG_APPLY_STATE: AtomicUsize = AtomicUsize::new(0);
static ORIG_MAKE_COMPOSITES: AtomicUsize = AtomicUsize::new(0);
static TITLE_TLS_INDEX: AtomicUsize = AtomicUsize::new(0);
static LIGHT_MARKER_TARGET: AtomicUsize = AtomicUsize::new(0);
static LIGHT_SET_VP_TARGET: AtomicUsize = AtomicUsize::new(0);
static LIGHT_4E70_TARGET: AtomicUsize = AtomicUsize::new(0);
static LIGHT_5120_TARGET: AtomicUsize = AtomicUsize::new(0);
static LIGHT_63B4_TARGET: AtomicUsize = AtomicUsize::new(0);
// Where each jumped-to split stub resumes the title after it has made the
// call it stands in for (the patched call site + 5).
static LIGHT_3F_RESUME: AtomicUsize = AtomicUsize::new(0);
static LIGHT_4E70_RESUME: AtomicUsize = AtomicUsize::new(0);
static LIGHT_5120_RESUME: AtomicUsize = AtomicUsize::new(0);
static LIGHT_49_RESUME: AtomicUsize = AtomicUsize::new(0);
static LIGHT_63B4_RESUME: AtomicUsize = AtomicUsize::new(0);
static P11_58_RESUME: AtomicUsize = AtomicUsize::new(0);
static P11_6D_RESUME: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// The blocks whose function this piece ran because a later one was the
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
        *table.add(TITLE_TLS_INDEX.load(Relaxed))
    }
}

/// The title's image, if there is one.
fn image() -> Option<usize> {
    PLACED.load(Ordering::Acquire).then(|| BASE.load(Relaxed))
}

/// The memory the title's uploads go to, and its functions for it.
#[cfg(not(test))]
fn uploads() -> Option<&'static names::Uploads> {
    static KNOWN: OnceLock<names::Uploads> = OnceLock::new();
    let base = image()?;
    // SAFETY: the title's words, set when it made the memory, long before it
    // records; its functions, by their verified code.
    Some(KNOWN.get_or_init(|| unsafe {
        let [card, cpu, len] = UPLOADS.map(|rva| ((base + rva) as *const usize).read());
        names::Uploads {
            cpu,
            card,
            len,
            take: std::mem::transmute::<usize, extern "system" fn(usize, u32, u32) -> usize>(base + TAKE_UPLOAD),
            constants: std::mem::transmute::<usize, extern "system" fn(usize, u32, *const u8, usize) -> usize>(base + UPLOAD_CONSTANTS),
            note: std::mem::transmute::<usize, extern "system" fn(usize, u32, usize)>(base + NOTE_BINDING),
        }
    }))
}
#[cfg(test)]
use names::tests::uploads;

// The counts behind [`report`].

/// Why a phase was whole in a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Whole {
    /// Looked at first ([`names::LEARN`]).
    Learning,
    /// Looked at again after a piece was given something wrong.
    Again,
    /// `LEONIDA_PHASE_SPLIT_COMPARE`.
    Compared,
    /// The title's list has no such phase to be recorded by a task, or no room.
    List,
    /// A piece of the frame before still runs.
    Running,
    Async,
    State,
    /// The hooks that show what is read by name are not there.
    Unseen,
}

const WHOLES: [(Whole, &str); 8] = [
    (Whole::Learning, "looked at first"),
    (Whole::Again, "looked at again"),
    (Whole::Compared, "to compare"),
    (Whole::List, "not in the list as expected"),
    (Whole::Running, "a piece of the frame before still ran"),
    (Whole::Async, "async compute is on"),
    (Whole::State, "a draw state no piece can begin with"),
    (Whole::Unseen, "the names not seen"),
];

/// Of one phase, since the last line; times in microseconds.
struct Counts {
    /// By [`Whole`].
    whole: [AtomicU64; WHOLES.len()],
    /// This frame: when the first began and the last ended, behind the start of
    /// the render phases (one more; 0: not there), and the work.
    began: AtomicU64,
    ended: AtomicU64,
    worked: AtomicU64,
    /// Of split frames, then of whole ones: how many, and the sums of the three.
    frames: [[AtomicU64; 4]; 2],
    /// By piece: its start, its length without the waits, and the waits.
    piece: [[AtomicU64; 3]; PIECES],
    /// By piece but the last: from its last step to its end, where the title closes
    /// its lists.
    closed: [AtomicU64; PIECES],
    /// When a thread first saw the first piece in the title's list this frame (0: not
    /// yet), and the sum of it behind the start of the render phases.
    seen: AtomicU64,
    first_seen: AtomicU64,
    /// Frames split in one piece fewer than asked.
    fewer: AtomicU64,
    /// Later pieces without their barrier: no context, no list.
    no_barrier: [AtomicU64; 2],
}

impl Counts {
    const fn new() -> Self {
        Self {
            whole: [const { AtomicU64::new(0) }; WHOLES.len()],
            began: AtomicU64::new(0),
            ended: AtomicU64::new(0),
            worked: AtomicU64::new(0),
            frames: [const { [const { AtomicU64::new(0) }; 4] }; 2],
            piece: [const { [const { AtomicU64::new(0) }; 3] }; PIECES],
            closed: [const { AtomicU64::new(0) }; PIECES],
            seen: AtomicU64::new(0),
            first_seen: AtomicU64::new(0),
            fewer: AtomicU64::new(0),
            no_barrier: [const { AtomicU64::new(0) }; 2],
        }
    }

    /// A thread looks for a phase to record and sees the first piece.
    fn first_is_there(&self) {
        if self.seen.load(Relaxed) == 0 {
            let now = now_us();
            if self.seen.compare_exchange(0, now.max(1), Relaxed, Relaxed).is_ok() {
                self.first_seen.fetch_add(now.saturating_sub(RUN_AT_US.load(Relaxed)), Relaxed);
            }
        }
    }

    fn frame_started(&self) {
        self.seen.store(0, Relaxed);
        self.began.store(u64::MAX, Relaxed);
        self.ended.store(0, Relaxed);
        self.worked.store(0, Relaxed);
    }

    /// A piece, or the whole phase, that began `began` microseconds into the
    /// render phases, ended `ended` and worked for `worked` of them.
    fn recorded(&self, began: u64, ended: u64, worked: u64) {
        self.began.fetch_min(began, Relaxed);
        self.ended.fetch_max(ended, Relaxed);
        self.worked.fetch_add(worked, Relaxed);
    }

    fn frame_ended(&self, split: bool) {
        let ended = self.ended.load(Relaxed);
        if ended == 0 {
            return;
        }
        let sums = &self.frames[usize::from(!split)];
        for (sum, n) in sums.iter().zip([1, self.began.load(Relaxed), ended, self.worked.load(Relaxed)]) {
            sum.fetch_add(n, Relaxed);
        }
    }
}

/// When the frame's render phases began.
static RUN_AT_US: AtomicU64 = AtomicU64::new(0);
/// Blocks' functions run again in an earlier piece ([`block_bound`]).
static REPLAYED: AtomicU64 = AtomicU64::new(0);

fn call_body(body: usize, this_ptr: usize, arg_u32: u32) -> u64 {
    // SAFETY: the byte-verified start of the phase's function.
    let body: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(BASE.load(Relaxed) + body) };
    body(this_ptr, arg_u32)
}

/// Calls of the later pieces' functions: each counts in a word of its own, or
/// the linker would make one function of them.
static CALLS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

// The later pieces' functions: the phase's own body, so that its prologue runs
// on the piece's thread; the stub at mark 3F (58) then goes on where the piece
// begins.
#[inline(never)]
extern "system" fn lighting_piece_1(this_ptr: usize, arg_u32: u32) -> u64 {
    CALLS[0].fetch_add(1, Relaxed);
    call_body(LIGHT_BODY, this_ptr, arg_u32)
}

#[inline(never)]
extern "system" fn lighting_piece_2(this_ptr: usize, arg_u32: u32) -> u64 {
    CALLS[1].fetch_add(1, Relaxed);
    call_body(LIGHT_BODY, this_ptr, arg_u32)
}

#[inline(never)]
extern "system" fn lighting_piece_3(this_ptr: usize, arg_u32: u32) -> u64 {
    CALLS[2].fetch_add(1, Relaxed);
    call_body(LIGHT_BODY, this_ptr, arg_u32)
}

#[inline(never)]
extern "system" fn lighting_piece_4(this_ptr: usize, arg_u32: u32) -> u64 {
    CALLS[4].fetch_add(1, Relaxed);
    call_body(LIGHT_BODY, this_ptr, arg_u32)
}

#[inline(never)]
extern "system" fn p11_piece_1(this_ptr: usize, arg_u32: u32) -> u64 {
    CALLS[3].fetch_add(1, Relaxed);
    call_body(P11_BODY, this_ptr, arg_u32)
}

/// The function of piece `piece` of `phase`, from 1.
fn entry(phase: usize, piece: usize) -> usize {
    match (phase, piece) {
        (0, 1) => lighting_piece_1 as *const () as usize,
        (0, 2) => lighting_piece_2 as *const () as usize,
        (0, 3) => lighting_piece_3 as *const () as usize,
        (0, _) => lighting_piece_4 as *const () as usize,
        _ => p11_piece_1 as *const () as usize,
    }
}

/// In place of `0x4ea5b20(list, phase)`, which gives a recorded phase back to
/// the list's pool: ours never enter it, but the thread's word is cleared as
/// the title does.
extern "system" fn safe_free_phase(list: usize, phase: usize) -> u64 {
    if SPLITS.iter().any(|split| split.piece_of(phase).is_some()) {
        // SAFETY: matches byte-verified `0x4ea5b43: mov qword ptr [rax + 0x10e8], 0`.
        unsafe { *((read_tls_base() + 0x10E8) as *mut usize) = 0 };
        return 0;
    }
    // SAFETY: the address the detour stored, of the function's moved start.
    let orig: extern "system" fn(usize, usize) -> u64 = unsafe { std::mem::transmute(ORIG_FREE_PHASE.load(Ordering::Acquire)) };
    orig(list, phase)
}

/// In place of [`APPLY_STATE`]: in a later piece, what the draw reads of the state
/// and the piece has not set is there first.
extern "system" fn apply_state(context: usize, changes: u64) -> u64 {
    // SAFETY: the address the detour stored, of the function's moved start.
    let original: extern "system" fn(usize, u64) -> u64 = unsafe { std::mem::transmute(ORIG_APPLY_STATE.load(Ordering::Acquire)) };
    match steps::here() {
        // SAFETY: the function's own arguments; the pipeline applied is one the
        // layer gave the title.
        Some(here) if here.from != 0 => unsafe {
            let takes = |at: usize| names::Takes { stencil: leonida_gpu::uses_stencil(at), factor: leonida_gpu::uses_blend_factor(at) };
            names::state_applied(&here, context, changes, |changes| original(context, changes), takes)
        },
        _ => original(context, changes),
    }
}

/// In place of [`MAKE_COMPOSITES`], as [`apply_state`] for the world matrix.
extern "system" fn make_composites(viewport: usize) -> u64 {
    // SAFETY: the address the detour stored, of the function's moved start.
    let original: extern "system" fn(usize) -> u64 = unsafe { std::mem::transmute(ORIG_MAKE_COMPOSITES.load(Ordering::Acquire)) };
    if let Some(here) = steps::here().filter(|here| here.from != 0 && viewport != 0) {
        // SAFETY: the viewport the title is about to read and write.
        unsafe { names::world_read(&here, viewport) };
    }
    original(viewport)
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

/// Puts the later pieces of a phase behind it in the title's list, `pieces` of
/// it in all.
fn inject(phase: usize, list: usize, base: usize, pieces: u8) -> Result<(), Whole> {
    let split = &SPLITS[phase];
    // SAFETY: called by the render thread at the start of `run_phases(list)`,
    // before it takes a phase from the ring.
    unsafe {
        let ring = Ring::of(list, split.id, usize::from(pieces) - 1).ok_or(Whole::List)?;
        let (at, src) = ring.find(base + split.function, split.id).ok_or(Whole::List)?;
        // Lighting that waits for something is not the phase this is written for.
        // Phase 11 does: its first piece keeps the semaphore, and the second waits
        // for the first to be past it ([`begin`]).
        if phase == 0 && (src as *const usize).read() != 0 {
            return Err(Whole::List);
        }
        // The previous frame's pieces must have finished before the records and
        // what they share are reused; otherwise this frame runs unsplit.
        if !claim_split_set(&split.in_flight, (1 << pieces) - 1) {
            return Err(Whole::Running);
        }
        names::PHASES[phase].frame_started(phase as u8, pieces);
        steps::frame_started(phase as u8);
        split.begun.store(0, Relaxed);
        split.pieces.store(pieces, Ordering::Release);
        let this = ((src + 0x10) as *const usize).read();
        let arg = ((src + 0x18) as *const u32).read();
        let made: Vec<usize> = (1..usize::from(pieces))
            .map(|piece| {
                split.records[piece].write(entry(phase, piece), this, arg, split.id);
                split.records[piece].addr()
            })
            .collect();
        // Only this exact instance becomes the first piece ([`begin`]).
        split.source.store(src, Ordering::Release);
        ring.insert_behind(at, &made);
    }
    Ok(())
}

/// Why `phase` is not to be split in this frame, before its list is looked at.
fn stays_whole(phase: usize, pieces: u8, whole_turn: bool) -> Option<Whole> {
    if !crate::hooks::names_are_seen() {
        return Some(Whole::Unseen);
    }
    let (bounds, n) = steps::bounds(phase as u8, pieces);
    let cuts = bounds[1..n].iter().map(|&step| steps::cut_of(phase as u8, step));
    match names::PHASES[phase].stays_whole(phase as u8, cuts) {
        Some(names::Whole::Learning) => Some(Whole::Learning),
        Some(names::Whole::Again) => Some(Whole::Again),
        Some(names::Whole::Async) => Some(Whole::Async),
        Some(names::Whole::State) => Some(Whole::State),
        None => whole_turn.then_some(Whole::Compared),
    }
}

/// The render thread begins a frame's render phases over `list`.
pub(super) fn run_started(list: usize) {
    if SPLITS.iter().all(|split| split.placed.load(Ordering::Acquire) < 2) {
        return;
    }
    let base = BASE.load(Relaxed);
    let now = now_us();
    report(now);
    RUN_AT_US.store(now, Relaxed);
    for by in &BLOCK_BY {
        by.store(0, Relaxed);
    }
    let whole_turn = compares() && (now / LINE_US).is_multiple_of(2);
    for (phase, split) in SPLITS.iter().enumerate() {
        split.counts.frame_started();
        split.pieces.store(0, Ordering::Release);
        let mut pieces = split.placed.load(Ordering::Acquire);
        if pieces < 2 {
            continue;
        }
        let mut whole = stays_whole(phase, pieces, whole_turn);
        if pieces as usize == PIECES && whole == Some(Whole::State) {
            // The cut that five have and four have not is no place to begin at.
            pieces -= 1;
            whole = stays_whole(phase, pieces, whole_turn);
        }
        let whole = whole.or_else(|| inject(phase, list, base, pieces).err());
        if whole.is_none() && pieces < split.placed.load(Relaxed) {
            split.counts.fewer.fetch_add(1, Relaxed);
        }
        if let Some(why) = whole {
            split.counts.whole[why as usize].fetch_add(1, Relaxed);
        }
    }
}

/// The render phases were recorded and submitted.
pub(super) fn run_ended() {
    for (phase, split) in SPLITS.iter().enumerate().filter(|(_, split)| split.placed.load(Ordering::Acquire) >= 2) {
        let pieces = split.pieces.load(Ordering::Acquire);
        split.counts.frame_ended(pieces >= 2);
        // (A piece that still runs has not left its names yet.)
        let done = split.in_flight.load(Ordering::Acquire) == 0;
        names::PHASES[phase].frame_ended(phase as u8, if done { pieces } else { 0 }, split.name);
    }
}

/// Whether a phase of this frame is in pieces.
pub(super) fn splits_now() -> bool {
    SPLITS.iter().any(|split| split.pieces.load(Ordering::Acquire) >= 2)
}

/// The phase and the piece a record of the title's list is, with function
/// `function`, of those split this frame.
fn piece_at(record: usize, function: usize) -> Option<(usize, usize)> {
    SPLITS.iter().enumerate().find_map(|(phase, split)| {
        let pieces = usize::from(split.pieces.load(Ordering::Acquire));
        if pieces < 2 {
            return None;
        }
        if split.source.load(Ordering::Acquire) == record {
            return Some((phase, 0));
        }
        (1..pieces).find(|&piece| entry(phase, piece) == function).map(|piece| (phase, piece))
    })
}

/// How a piece counts where a thread looks for the longest task
/// (`super::longfirst`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rank {
    /// What is left of its phase from its beginning on, in microseconds: the
    /// pieces start in their order, and ahead of what is shorter than that.
    pub(super) us: u32,
    /// The first piece, whose record is that of the whole phase.
    pub(super) first: bool,
    /// It waits for a piece no thread has begun, or for what it needed in its
    /// first moments the frame before: it is not started ahead of its turn, or a
    /// thread would stand in it.
    pub(super) behind: bool,
}

/// What a piece is taken to last before one was measured.
const PIECE_GUESS_US: u32 = 6_000;

/// The rank of the task whose phase's record is at `record`, with function
/// `function`; `None` if it is no piece.
pub(super) fn rank(record: usize, function: usize) -> Option<Rank> {
    let (phase, piece) = piece_at(record, function)?;
    let split = &SPLITS[phase];
    if piece == 0 {
        split.counts.first_is_there();
    }
    let pieces = usize::from(split.pieces.load(Ordering::Acquire));
    let takes = |piece: usize| match split.takes[piece].load(Relaxed) {
        0 => PIECE_GUESS_US,
        us => us,
    };
    let before = (1u32 << piece) - 1;
    let behind = split.begun.load(Ordering::Acquire) & before != before
        || !steps::done(phase as u8, names::PHASES[phase].early(piece as u8));
    Some(Rank { us: (piece..pieces).map(takes).sum(), first: piece == 0, behind })
}

/// Held by every test that uses the state of the pieces: it is the process's.
#[cfg(test)]
pub(super) fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A lighting phase in three pieces of `takes`, for `super::longfirst`'s tests:
/// the record at `source` is its first, begun or not. The functions of the two
/// others.
#[cfg(test)]
pub(super) fn pieces_for_a_test(source: usize, takes: [u32; 3], first_begun: bool) -> [usize; 2] {
    let split = &SPLITS[0];
    split.pieces.store(3, Ordering::Release);
    split.source.store(if first_begun { 0 } else { source }, Ordering::Release);
    split.begun.store(u32::from(first_begun), Ordering::Release);
    for (at, us) in split.takes.iter().zip(takes) {
        at.store(us, Relaxed);
    }
    [entry(0, 1), entry(0, 2)]
}

/// No phase is in pieces, for the tests behind [`pieces_for_a_test`].
#[cfg(test)]
pub(super) fn no_pieces_for_a_test() {
    for split in &SPLITS {
        split.pieces.store(0, Ordering::Release);
        split.source.store(0, Ordering::Release);
        split.begun.store(0, Ordering::Release);
    }
}

/// A piece, or a whole phase of those that are split, being recorded by this
/// thread until it is dropped, however it ends.
pub(super) struct Part {
    here: Here,
    began: u64,
    /// What it had waited when [`begin`] gave it out.
    waited: u64,
}

impl Part {
    /// Microseconds this part waited for another since [`begin`]: no work of its
    /// own.
    pub(super) fn blocked_us(&self) -> u32 {
        steps::waited_us().saturating_sub(self.waited).min(u64::from(u32::MAX)) as u32
    }
}

/// A whole phase that is looked at is being recorded: one at a time.
static LOOKED_AT: [AtomicBool; 2] = [const { AtomicBool::new(false) }; 2];

/// This thread records the phase whose record is at `record` and whose function
/// is at `fn_rva` in the title, in `context` (and `compute`, the second one a
/// task has with async compute on); what the phase waits for is there. `None`
/// for a phase that is never split.
pub(super) fn begin(record: usize, fn_rva: usize, context: usize, compute: usize) -> Option<Part> {
    let (phase, split) = SPLITS.iter().enumerate().find(|(_, split)| {
        split.placed.load(Ordering::Acquire) >= 2 && (split.function == fn_rva || split.piece_of(record).is_some())
    })?;
    let pieces = split.pieces.load(Ordering::Acquire);
    let piece = split.piece_of(record).or_else(|| take_split_source(&split.source, record).then_some(0));
    let here = match piece {
        Some(piece) => Here::of(phase as u8, piece, pieces),
        // A second one beside the one that is split, or that is looked at, is the title's alone.
        None if pieces >= 2 || LOOKED_AT[phase].swap(true, Ordering::AcqRel) => return None,
        None => Here::of(phase as u8, 0, 1),
    };
    TLS_REPLAYED.set(0);
    steps::begin(here);
    if compute != 0 {
        names::saw_async(phase as u8);
    }
    // SAFETY: the task's context, on the thread that records it, from here to
    // `Part`'s end.
    unsafe { names::begin(&here, context) };
    if !here.whole {
        held::begun(here.phase, here.piece, names::PHASES[phase].early(here.piece));
        split.begun.fetch_or(1 << here.piece, Ordering::AcqRel);
        if phase == 1 && here.piece != 0 {
            // What phase 11 waits for: the first piece's thread waited for it.
            names::needs(&here, 1, held::Why::Memory);
        }
    }
    Some(Part { here, began: now_us(), waited: steps::waited_us() })
}

impl Drop for Part {
    fn drop(&mut self) {
        let here = &self.here;
        let split = &SPLITS[usize::from(here.phase)];
        let waited = steps::waited_us();
        // Whatever path it took: what it leaves is there or lost, then all its
        // steps are done, so nobody waits for it for ever.
        names::left(here, here.is_last());
        steps::left(here);
        steps::forget();
        let (now, run_at) = (now_us(), RUN_AT_US.load(Relaxed));
        let (began, length) = (self.began.saturating_sub(run_at), now.saturating_sub(self.began));
        let work = length.saturating_sub(waited - self.waited);
        split.counts.recorded(began, now.saturating_sub(run_at), work);
        if here.whole {
            LOOKED_AT[usize::from(here.phase)].store(false, Ordering::Release);
            return;
        }
        let piece = usize::from(here.piece);
        split.counts.closed[piece].fetch_add(steps::closing_us(), Relaxed);
        for (sum, us) in split.counts.piece[piece].iter().zip([began, work, waited]) {
            sum.fetch_add(us, Relaxed);
        }
        let takes = &split.takes[piece];
        let (old, us) = (takes.load(Relaxed), work.clamp(1, 50_000) as u32);
        takes.store(if old == 0 { us } else { (old * 7 + us) / 8 }, Relaxed);
        // Last: every signal of this piece is out, so the next frame may
        // reuse the records and what the pieces share.
        split.in_flight.fetch_and(!(1 << piece), Ordering::Release);
    }
}

// What a later piece is given at its start.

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

/// The registers of the title's that a stub keeps, which its helper may change where
/// it sends a piece elsewhere.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Registers {
    rdi: usize,
    rsi: usize,
    rbp: usize,
    r14: usize,
}

/// The registers A1 is entered with, as the title works them out at
/// `0x15b4dd8..0x15b4e4b`: `dil` as A2's ([`read_light_a2_dil`]), `sil` its contrary,
/// `bpl` the nested scene's second bit (0 without the first), `r14b` whether the pass at
/// `0x15b4e7c` is left out. Only their low bytes are looked at. Each is a question
/// that changes nothing, and the first piece asks the same ones.
fn light_a1_registers(dil: usize, asks: [impl Fn() -> u8; 3]) -> Registers {
    let [nested, second, leaves_out] = asks;
    Registers { rdi: dil, rsi: dil ^ 1, rbp: if nested() != 0 { second().into() } else { 0 }, r14: leaves_out().into() }
}

/// The context of this thread's task.
fn context() -> usize {
    // SAFETY: the title's word for it, on a recording thread.
    unsafe { *((read_tls_base() + 0x12A8) as *const usize) }
}

/// The thread's own viewport, which the title keeps at `tls+0x12b8`; and its
/// block of words.
#[cfg(not(test))]
fn viewport() -> usize {
    // SAFETY: the title's word for it, on a recording thread.
    unsafe { *((read_tls_base() + 0x12B8) as *const usize) }
}
#[cfg(not(test))]
fn thread_block() -> usize {
    read_tls_base()
}
/// This thread's elements of the title's arrays that have one for each thread.
#[cfg(not(test))]
fn own_elements() -> Vec<found::Element> {
    // SAFETY: the title's words for them, on a recording thread.
    let [index, flag] = [0x1294, 0x1110].map(|at| unsafe { *((read_tls_base() + at) as *const u8) });
    super::elements_of(index, flag)
}
#[cfg(test)]
use names::tests::{own_elements, thread_block, viewport};

/// Makes the viewport at `at` the thread's, as the title does wherever it sets or
/// changes one: what is made of it for the shaders is made anew.
///
/// # Safety
/// `at` is a viewport of the title's (or a copy); on a recording thread.
unsafe fn set_viewport(at: usize) {
    if let Some(base) = image() {
        // SAFETY: the title's function, by its verified code; by contract.
        unsafe {
            let set: extern "system" fn(usize) = std::mem::transmute(base + SITE_LIGHT_VP.target);
            set(at);
        }
    }
}

/// Begins `here`, a later piece, behind the phase's prologue: its list, a
/// barrier in it behind all before it, and a context like the whole phase's at
/// this cut.
///
/// # Safety
/// On the piece's recording thread behind the prologue.
unsafe fn start(base: usize, here: &Here) {
    let counts = &SPLITS[usize::from(here.phase)].counts;
    let gctx = context();
    if gctx == 0 || !names::records_in(gctx) {
        counts.no_barrier[0].fetch_add(1, Relaxed);
        names::PHASES[usize::from(here.phase)].lost_one();
        return;
    }
    // SAFETY: the title's function by its verified address, for the thread's
    // context; by contract.
    unsafe {
        // The context's command list, which the title begins at its first use.
        let list = (gctx + 0x1_27C8) as *const usize;
        if list.read_volatile() == 0 {
            let begin_list: extern "system" fn(usize) = std::mem::transmute(base + 0x18_8430);
            begin_list(gctx + 0x1_2780);
        }
        if !leonida_gpu::order_behind_earlier(list.read_volatile()) {
            counts.no_barrier[1].fetch_add(1, Relaxed);
        }
        names::start_empty(here);
    }
}

/// At mark 3F, behind the prologue. The first piece and a whole phase go on (0).
/// For the later pieces: what the passes before them leave on the thread, the
/// registers their first instructions expect, and where they begin.
extern "C" fn on_light_at_3f(this_ptr: usize, registers: *mut Registers) -> usize {
    let Some(here) = steps::here().filter(|here| here.phase == 0) else { return 0 };
    if here.from == 0 {
        names::prologue_ended(&here);
        steps::at(0, 1);
        return 0;
    }
    let base = BASE.load(Relaxed);
    // SAFETY: on the piece's recording thread after the prologue set up the
    // thread's words and context; `registers` are the stub's.
    unsafe {
        let tls = read_tls_base();
        if here.from > steps::CUT_A1 {
            // The depth copy (`0x11018c0`) is Part A's, submitted before; A1 makes it, and
            // sets both words itself ahead of it.
            *((tls + 0x973) as *mut u8) = 1;
            *((tls + 0x974) as *mut u32) = 0;
        }
        if here.from > steps::CUT_A2 {
            // The reflections' words, set in A (`0x15b5723`, `0x15b5728`) and
            // read by B and C.
            *((tls + 0x9A0) as *mut u32) = 0;
            *((tls + 0x9A4) as *mut u8) = 1;
            *((tls + 0x9A5) as *mut u8) = 0;
        }
        start(base, &here);
        // Part A2 (`0x15b5120..0x15b59ea`) tests `dil` worked out in A1
        // three times before `0x15b59ed: mov rdi, rbx`; B and C sit after
        // it and expect `rdi == rbx` (`this_ptr`).
        let dil = || read_light_a2_dil((base + 0x8FD_C570) as *const usize);
        match here.from {
            steps::CUT_A1 => {
                let ask = |rva: usize| move || std::mem::transmute::<usize, extern "system" fn() -> u8>(base + rva)();
                *registers = light_a1_registers(dil(), [NESTED_SCENE, NESTED_SCENE_2, LEAVES_4E7C_OUT].map(ask));
            }
            steps::CUT_A2 => (*registers).rdi = dil(),
            _ => (*registers).rdi = this_ptr,
        }
    }
    base + match here.from {
        steps::CUT_A1 => LIGHT_A1,
        steps::CUT_A2 => LIGHT_A2,
        steps::CUT_B => LIGHT_B,
        _ => LIGHT_C,
    }
}

/// This thread is at the cut ahead of `step` of `phase`: whether its piece ends
/// here, and then what it leaves by name is kept and all it records is done.
fn ends_at(phase: u8, step: u8) -> bool {
    if !steps::at(phase, step) {
        return false;
    }
    if let Some(here) = steps::here() {
        // SAFETY: on the piece's thread, ahead of the epilogue that clears its context.
        unsafe { names::end(&here, uploads()) };
        steps::left(&here);
        steps::forget();
    }
    true
}

fn light_cut(step: u8) -> usize {
    if ends_at(0, step) { BASE.load(Relaxed) + LIGHT_EPILOG } else { 0 }
}

/// At `0x15b4e70`, where the title ends a block's table: in five pieces Part A ends
/// behind that call. So the call is made here, ahead of what is noted of the cut, and
/// the title goes on behind it.
extern "C" fn on_light_at_4e70() -> usize {
    if steps::here().is_none_or(|here| here.phase != 0) {
        return 0;
    }
    // SAFETY: what the title calls here, with the argument it has in `rcx`.
    unsafe {
        let end_block: extern "system" fn(usize) = std::mem::transmute(LIGHT_4E70_TARGET.load(Relaxed));
        end_block(context());
    }
    match light_cut(steps::CUT_A1) {
        0 => LIGHT_4E70_RESUME.load(Relaxed),
        epilog => epilog,
    }
}

/// At `0x15b5120`, right after the depth copy with no render target bound: in
/// four and five pieces the one before Part A2 ends here.
extern "C" fn on_light_at_5120() -> usize {
    light_cut(steps::CUT_A2)
}

/// At mark 49: Part A (A2 of four and more) ends here.
extern "C" fn on_light_at_49() -> usize {
    light_cut(steps::CUT_B)
}

/// At `0x15b63b4`, before mark 4E: of three pieces and more Part B ends here.
extern "C" fn on_light_at_63b4() -> usize {
    light_cut(steps::CUT_C)
}

/// At mark 58 of phase 11, behind its prologue: Part B is given what its
/// passes find and goes to mark 6D.
extern "C" fn on_p11_at_58(this_ptr: usize) -> usize {
    let Some(here) = steps::here().filter(|here| here.phase == 1) else { return 0 };
    if here.from == 0 {
        names::prologue_ended(&here);
        steps::at(1, 1);
        return 0;
    }
    let base = BASE.load(Relaxed);
    // SAFETY: on Part B's thread after the prologue set `r15 = tls+0x12a8`,
    // `rsi` the context and `rdi` `this`; the title's functions by their
    // byte-verified addresses.
    unsafe {
        // The title's last two before the cut (`0x1259080`, `0x1259087`): its
        // viewport for this thread, then what it binds by name.
        let index = *((read_tls_base() + 0x1294) as *const u8) as usize;
        set_viewport(this_ptr + 0x7C0 + index * VIEWPORT_SIZE);
        start(base, &here);
        let gctx = context();
        if gctx != 0 {
            let bind_g0: extern "system" fn(u32) = std::mem::transmute(base + 0x50C_C3C0);
            bind_g0(0);
            names::bound_at_the_cut(&here, uploads());
            let view: extern "system" fn() -> usize = std::mem::transmute(base + SCENE_COLOUR_VIEW);
            let track: TrackUse = std::mem::transmute(base + TRACK_USE);
            track_scene_colour(gctx, view(), ((base + TEXTURES) as *const u16).read(), track);
        }
    }
    base + P11_B
}

/// At mark 6D: Part A of phase 11 closes its render targets and goes to the
/// phase's last step.
extern "C" fn on_p11_at_6d() -> usize {
    if !ends_at(1, steps::CUT_P11) {
        return 0;
    }
    // SAFETY: the thread's live context.
    unsafe { clear_p11_rt_active_flag(context()) };
    BASE.load(Relaxed) + P11_END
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
static VIEWPORTS: [Viewport; PIECES] = [const { Viewport(UnsafeCell::new([0; VIEWPORT_SIZE])) }; PIECES];

/// Where the lighting phase makes its viewport `original` the thread's: a
/// piece's own copy of it, which its passes then write matrices into; 0 for a
/// whole phase, which has the title's.
extern "C" fn on_light_vp(original: usize) -> usize {
    let Some(here) = steps::here().filter(|here| original != 0 && here.phase == 0 && !here.whole) else { return 0 };
    let copy = VIEWPORTS[usize::from(here.piece)].0.get().cast::<u8>();
    // SAFETY: the title's object, which no piece writes, as each has its copy;
    // this piece's own.
    unsafe { std::ptr::copy_nonoverlapping(original as *const u8, copy, VIEWPORT_SIZE) };
    copy as usize
}

// The shared tables of the title's global blocks.

use names::BLOCKS;

/// Which piece was the first to bind each block this frame: its phase and its
/// place in the phase's order, from 1 each.
static BLOCK_BY: [AtomicU8; BLOCKS] = [const { AtomicU8::new(0) }; BLOCKS];

/// This thread's piece, as [`BLOCK_BY`] has it (0: none).
fn piece_order() -> u8 {
    steps::here().filter(|here| !here.whole).map_or(0, |here| (here.phase + 1) << 4 | (here.piece + 1))
}

/// Whether the piece `me` lost its turn at a block that `by` was first to
/// bind: `by` is a later piece of the same phase.
fn lost_turn(me: u8, by: u8) -> bool {
    me != 0 && by >> 4 == me >> 4 && by & 15 > me & 15
}

/// Whether this thread's binds of blocks are looked at.
pub(crate) fn watches_blocks() -> bool {
    steps::here().is_some()
}

/// Whether this thread's piece binds block `block` for the first time behind a
/// later piece that was the frame's first.
pub(crate) fn lost_block(block: usize) -> bool {
    BLOCK_BY.get(block).is_some_and(|by| lost_turn(piece_order(), by.load(Relaxed))) && TLS_REPLAYED.get() & 1 << block == 0
}

/// The layout of block `block`'s shared table this frame, as `title+0x4fd29c0`
/// finds the table and `title+0x4fd29ee` its layout.
fn layout_of(block: usize) -> usize {
    let Some(base) = image() else { return 0 };
    // SAFETY: the title's table objects, in its image.
    unsafe {
        let current = ((base + 0x765_1188) as *const u32).read() as usize;
        let object = ((base + 0x765_0D90 + block * 16 + current * 8) as *const usize).read();
        if object == 0 { 0 } else { ((object + 8) as *const usize).read() & !3 }
    }
}

/// This thread is about to bind global block `block`, whose table is written
/// this frame when `written` says so. A later piece waits for its turn and has the
/// names the table takes ready ([`names::block_turn`]), ahead of the lock the
/// tables are written under. `inside`: it holds one, as it binds this block in
/// another's function; then it does not wait.
pub(crate) fn block_turn(block: usize, inside: bool, written: impl Fn() -> bool) {
    let Some(here) = steps::here() else { return };
    names::block_turn(&here, block, inside, &written);
    if here.from != 0 && !written() {
        // SAFETY: the block's own layout.
        unsafe { names::block_first(&here, layout_of(block), inside) };
    }
}

/// This thread binds global block `block` into `gctx`, whose table is
/// `written` this frame or not: `original` binds it (and writes it first).
/// The caller holds the lock the tables are written under.
pub(crate) fn block_bound(gctx: usize, block: usize, written: bool, original: impl FnOnce() -> u64) -> u64 {
    if block >= BLOCKS {
        return original();
    }
    if written {
        if lost_block(block)
            && let Some(base) = image()
        {
            TLS_REPLAYED.set(TLS_REPLAYED.get() | 1 << block);
            REPLAYED.fetch_add(1, Relaxed);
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
    BLOCK_BY[block].store(piece_order(), Relaxed);
    let result = original();
    if let Some(here) = steps::here().filter(|here| here.whole) {
        // SAFETY: the block's own layout.
        unsafe { names::block_filled(&here, layout_of(block)) };
    }
    result
}

pub(crate) use names::{table_filled, table_read};

// The seven stubs at the cuts and behind the prologues are entered by a `jmp`
// written over a title `call` (`install_sites`, `SiteHook::Jump`), so no return
// address is pushed on either the stack or a CET shadow stack. Each stub keeps the call's
// integer and float argument registers, asks its Rust helper (a normal
// `call` that returns with `ret`) where to go, and then either jumps into
// the title (a split part's redirect: the stack is exactly as it was at the
// call site) or makes the original call itself, at the call site's stack
// pointer so the callee sees the same frame, and jumps back to the
// instruction after the patched call.
//
// Stack: the title's call site has rsp 16-aligned; four pushes keep it so,
// and `sub rsp, 0x80` reserves the 32-byte shadow space, xmm0..xmm3 and the
// registers a helper may change (`Registers`; at mark 3F). The helpers' first
// argument is `this`: `rbx` in lighting, `rdi` in phase 11.
macro_rules! split_stub {
    ($name:literal, $this:literal, $on:ident, $target:ident, $resume:ident) => {
        std::arch::global_asm!(
            concat!(".globl ", $name),
            concat!($name, ":"),
            "push rcx",
            "push rdx",
            "push r8",
            "push r9",
            "sub rsp, 0x80",
            "movups [rsp + 0x20], xmm0",
            "movups [rsp + 0x30], xmm1",
            "movups [rsp + 0x40], xmm2",
            "movups [rsp + 0x50], xmm3",
            "mov [rsp + 0x60], rdi",
            "mov [rsp + 0x68], rsi",
            "mov [rsp + 0x70], rbp",
            "mov [rsp + 0x78], r14",
            concat!("mov rcx, ", $this),
            "lea rdx, [rsp + 0x60]",
            "call {on}",
            "movups xmm0, [rsp + 0x20]",
            "movups xmm1, [rsp + 0x30]",
            "movups xmm2, [rsp + 0x40]",
            "movups xmm3, [rsp + 0x50]",
            "mov rdi, [rsp + 0x60]",
            "mov rsi, [rsp + 0x68]",
            "mov rbp, [rsp + 0x70]",
            "mov r14, [rsp + 0x78]",
            "add rsp, 0x80",
            "pop r9",
            "pop r8",
            "pop rdx",
            "pop rcx",
            "test rax, rax",
            "jnz 2f",
            "call qword ptr [rip + {target}]",
            "jmp qword ptr [rip + {resume}]",
            "2:",
            "jmp rax",
            on = sym $on,
            target = sym $target,
            resume = sym $resume,
        );
    };
}
split_stub!("leonida_light_at_3f", "rbx", on_light_at_3f, LIGHT_MARKER_TARGET, LIGHT_3F_RESUME);
split_stub!("leonida_light_at_4e70", "rbx", on_light_at_4e70, LIGHT_4E70_TARGET, LIGHT_4E70_RESUME);
split_stub!("leonida_light_at_5120", "rbx", on_light_at_5120, LIGHT_5120_TARGET, LIGHT_5120_RESUME);
split_stub!("leonida_light_at_49", "rbx", on_light_at_49, LIGHT_MARKER_TARGET, LIGHT_49_RESUME);
split_stub!("leonida_light_at_63b4", "rbx", on_light_at_63b4, LIGHT_63B4_TARGET, LIGHT_63B4_RESUME);
split_stub!("leonida_p11_at_58", "rdi", on_p11_at_58, LIGHT_MARKER_TARGET, P11_58_RESUME);
split_stub!("leonida_p11_at_6d", "rdi", on_p11_at_6d, LIGHT_MARKER_TARGET, P11_6D_RESUME);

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

/// What the title's calls at the other places call, by the number of the stub
/// ([`stub`]).
static STEP_TARGETS: [AtomicUsize; STUBS] = [const { AtomicUsize::new(0) }; STUBS];
const STUBS: usize = 128;
/// The stub of the mirrors' pass (`SITE_LIGHT_49B`), which is no step's.
const STUB_MIRRORS: usize = 0;

/// The number of the stub at the place ahead of `step` of `phase`.
fn stub(phase: u8, step: u8) -> usize {
    usize::from(phase) << 6 | usize::from(step)
}

/// A thread is at the place of stub `number`, ahead of the call there.
extern "C" fn on_step(number: usize) {
    if number == STUB_MIRRORS {
        if let Some(here) = steps::here().filter(|here| here.phase == 0) {
            names::needs(&here, steps::MIRRORS_NEED, held::Why::Memory);
        }
    } else {
        steps::at((number >> 6) as u8, (number & 63) as u8);
    }
}

// The stubs of the places that are no cut, 16 bytes each, called in place of the
// title's function there: each says where it is ([`on_step`]) with the call's
// arguments kept, then jumps to that function, which returns to the title.
//
// Stack: behind the title's call rsp is 8 past 16; the number and four pushes
// more leave it at 16, and `sub rsp, 0x60` has the shadow space and xmm0..xmm3.
std::arch::global_asm!(
    ".p2align 4",
    ".globl leonida_step_stubs",
    "leonida_step_stubs:",
    ".set leonida_step, 0",
    ".rept 128",
    ".byte 0x6a, leonida_step",
    "jmp leonida_step_common",
    ".p2align 4",
    ".set leonida_step, leonida_step + 1",
    ".endr",
    "leonida_step_common:",
    "push rcx",
    "push rdx",
    "push r8",
    "push r9",
    "sub rsp, 0x60",
    "movups [rsp + 0x20], xmm0",
    "movups [rsp + 0x30], xmm1",
    "movups [rsp + 0x40], xmm2",
    "movups [rsp + 0x50], xmm3",
    "mov rcx, [rsp + 0x80]",
    "call {on}",
    "movups xmm0, [rsp + 0x20]",
    "movups xmm1, [rsp + 0x30]",
    "movups xmm2, [rsp + 0x40]",
    "movups xmm3, [rsp + 0x50]",
    "add rsp, 0x60",
    "pop r9",
    "pop r8",
    "pop rdx",
    "pop rcx",
    "pop rax",
    "lea r10, [rip + {targets}]",
    "jmp qword ptr [r10 + rax * 8]",
    on = sym on_step,
    targets = sym STEP_TARGETS,
);

unsafe extern "C" {
    fn leonida_step_stubs();
    fn leonida_light_vp();
    fn leonida_light_at_3f();
    fn leonida_light_at_4e70();
    fn leonida_light_at_5120();
    fn leonida_light_at_49();
    fn leonida_light_at_63b4();
    fn leonida_p11_at_58();
    fn leonida_p11_at_6d();
}

/// How long a line in the log is about.
const LINE_US: u64 = 10_000_000;

/// Every ten seconds, what was done per frame. The render thread's alone.
fn report(now: u64) {
    static WINDOW: AtomicU64 = AtomicU64::new(u64::MAX);
    let window = now / LINE_US;
    let last = WINDOW.swap(window, Relaxed);
    if last != u64::MAX && last != window {
        for (phase, split) in SPLITS.iter().enumerate().filter(|(_, split)| split.placed.load(Relaxed) >= 2) {
            tracing::info!("phase split: {}", report_line(phase, split));
        }
    }
}

/// What a phase was since the last line.
fn report_line(phase: usize, split: &Split) -> String {
    let c = &split.counts;
    let take = |n: &AtomicU64| n.swap(0, Relaxed) as f64;
    let [cut, whole] = c.frames.each_ref().map(|sums| sums.each_ref().map(take));
    let times = |[frames, began, ended, worked]: [f64; 4]| {
        let ms = |us: f64| us / 1e3 / frames.max(1.0);
        format!("{:.2} to {:.2} ms, {:.2} ms of work", ms(began), ms(ended), ms(worked))
    };
    let pieces = split.placed.load(Relaxed);
    let parts: Vec<String> = c.piece[..usize::from(pieces)]
        .iter()
        .map(|sums| {
            let [began, worked, waited] = sums.each_ref().map(|n| take(n) / 1e3 / cut[0].max(1.0));
            format!("{began:.1}+{worked:.1} ({waited:.1})")
        })
        .collect();
    let ms = |sum: &AtomicU64| take(sum) / 1e3 / cut[0].max(1.0);
    let closed: Vec<String> = c.closed[..usize::from(pieces) - 1].iter().map(|sum| format!("{:.1}", ms(sum))).collect();
    let why = c.whole.each_ref().map(|n| n.swap(0, Relaxed));
    let kept: u64 = why.iter().sum();
    let why: Vec<String> = why.iter().zip(WHOLES).filter(|(n, _)| **n != 0).map(|(n, (_, says))| format!("{n} {says}")).collect();
    let [no_context, no_list] = c.no_barrier.each_ref().map(|n| n.swap(0, Relaxed));
    format!(
        "{} in {pieces} pieces in {:.0} frames, {}; pieces start + work (waits), ms: {}\n  the first in the title's list \
         from {:.1} ms on; from their last step to their end: {}; {} frames in one piece fewer\n  held longest, ms a frame: {}\n  whole in \
         {kept} frames ({}), {}\n  {}\n  \
         draw state at the cuts: {}; {} shared tables a later piece was first to bind; {} pieces without their barrier (no context \
         {no_context}, no list {no_list}), expected 0; {} waits given up, expected 0\n  a thread's constants at the cuts as in the frame before: {}\n  longest steps, ms: {}",
        split.name,
        cut[0],
        times(cut),
        parts.join(", "),
        ms(&c.first_seen),
        closed.join(", "),
        c.fewer.swap(0, Relaxed),
        held::says(phase as u8, cut[0], names::called_why),
        if why.is_empty() { "none".to_string() } else { why.join(", ") },
        times(whole),
        names::PHASES[phase].says(phase as u8, cut[0]),
        names::PHASES[phase].state_says(),
        REPLAYED.swap(0, Relaxed),
        no_context + no_list,
        steps::GIVEN_UP.swap(0, Relaxed),
        constants::says(phase as u8),
        steps::says(phase as u8),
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
    for (phase, split) in SPLITS.iter().enumerate() {
        let pieces = asked(phase as u8);
        if pieces < 2 {
            continue;
        }
        match place(base, phase as u8) {
            Ok(places) => {
                split.placed.store(pieces, Ordering::Release);
                tracing::info!(places, "phase split: {} in {pieces} pieces (LEONIDA_PHASE_SPLIT, LEONIDA_PHASE_SPLIT_11)", split.name);
            }
            Err(e) => tracing::warn!("phase split: {} not placed, it stays whole: {e}", split.name),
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
        for ((rva, entry), ours, original) in [
            (&APPLY_STATE, apply_state as *const () as usize, &ORIG_APPLY_STATE),
            (&MAKE_COMPOSITES, make_composites as *const () as usize, &ORIG_MAKE_COMPOSITES),
        ] {
            leonida_loader::detour(base + rva, entry, &[], ours, original).map_err(|e| format!("title+{rva:#x} not detoured: {e}"))?;
        }
        for (rva, upper, registers) in STENCIL_LOADS {
            let [byte, whole] = stencil_load(upper, registers);
            leonida_loader::patch(base + rva, &byte[..], &whole).map_err(|e| format!("title+{rva:#x} not patched: {e}"))?;
        }
    }
    TITLE_TLS_INDEX.store(index as usize, Ordering::Release);
    BASE.store(base, Ordering::Release);
    PLACED.store(true, Ordering::Release);
    for (target, rva) in [
        (&LIGHT_MARKER_TARGET, 0x36_9A50),
        (&LIGHT_SET_VP_TARGET, SITE_LIGHT_VP.target),
        (&LIGHT_4E70_TARGET, SITE_LIGHT_4E70.target),
        (&LIGHT_5120_TARGET, SITE_LIGHT_5120.target),
        (&LIGHT_63B4_TARGET, SITE_LIGHT_63B4.target),
        (&STEP_TARGETS[STUB_MIRRORS], SITE_LIGHT_49B.target),
    ] {
        target.store(base + rva, Ordering::Release);
    }
    for (resume, site) in [
        (&LIGHT_3F_RESUME, SITE_LIGHT_3F),
        (&LIGHT_4E70_RESUME, SITE_LIGHT_4E70),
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

/// What goes over each place of `phase`.
fn hooks(phase: u8) -> Vec<(CallSitePatch, SiteHook)> {
    let call = |f: usize| SiteHook::Call(f);
    let of_stub = |number: usize| call(leonida_step_stubs as *const () as usize + number * 16);
    let own: Vec<(CallSitePatch, unsafe extern "C" fn())> = if phase == 0 {
        vec![
            (SITE_LIGHT_3F, leonida_light_at_3f),
            (SITE_LIGHT_4E70, leonida_light_at_4e70),
            (SITE_LIGHT_5120, leonida_light_at_5120),
            (SITE_LIGHT_49, leonida_light_at_49),
            (SITE_LIGHT_63B4, leonida_light_at_63b4),
        ]
    } else {
        vec![(SITE_P11_58, leonida_p11_at_58), (SITE_P11_6D, leonida_p11_at_6d)]
    };
    let mut out: Vec<_> = (1u8..)
        .zip(steps::places(phase))
        .map(|(step, place)| match own.iter().find(|(site, _)| site.rva == place.rva) {
            Some(&(site, stub)) => (site, SiteHook::Jump(stub as *const () as usize)),
            None => (*place, of_stub(stub(phase, step))),
        })
        .collect();
    if phase == 0 {
        out.push((SITE_LIGHT_VP, call(leonida_light_vp as *const () as usize)));
        out.push((SITE_LIGHT_49B, of_stub(STUB_MIRRORS)));
    }
    out
}

/// Places everything of `phase`, or nothing. How many places that is.
fn place(base: usize, phase: u8) -> Result<usize, String> {
    let hooks = hooks(phase);
    for (step, place) in (1u8..).zip(steps::places(phase)) {
        STEP_TARGETS[stub(phase, step)].store(base + place.target, Ordering::Release);
    }
    // SAFETY: the image of the build the places are of, mapped at `base`,
    // before any title thread runs.
    unsafe {
        if phase == 0 {
            verify_byte_checks(base, &LIGHT_TARGET_CHECKS)?;
            verify_tls_load_check(base, &LIGHT_49_TARGET_CHECK)?;
        } else {
            verify_byte_checks(base, &P11_TARGET_CHECKS)?;
        }
        install_sites(base, &hooks)?;
    }
    Ok(hooks.len())
}

#[cfg(test)]
mod tests;
