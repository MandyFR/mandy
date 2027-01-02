//! The step of an animation node that has begun also ends (`LEONIDA_NODE_STEP`).
//!
//! An update of somebody's animation goes from node to node. A node's step has a beginning, which takes the node's lock, and an end, which gives it back; what is
//! below the node runs between them, and may have the step wait and be taken up again later. The title asks whether the node is left out (its body is the
//! physics' at the moment) three times: in front of the step, in its beginning and in its end. When somebody falls in between, the end is left out
//! as well. Then the lock stays taken, the next update that does not leave the node out waits for it for ever, and the game stands still.
//!
//! Now it is asked once, in front of the step, and not while one is open. The beginning and the end do not ask: nobody but the step calls them.
//!
//! On by default, in both engines. No report is known to be of this: what goes wrong was read in the title's code. All three places are changed or none, and only
//! where the functions are the ones that were read.
//!
//! Adapted from a GPL-3.0-or-later port (README): what is wrong, and the three places.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use leonida_core::title_code::{Code, call_bytes};

use crate::half_done::{Change, change};

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// `(parameters, body)`: whether the node is left out.
const LEFT_OUT: usize = 0x50E_49A0;
/// `(task, time, which)`: the step, of one of two kinds; and where it asks. In the task's byte `OPEN` a bit for each kind, which is 0 while a step of it is open.
const STEP: (usize, Code) = (0x50E_4750, Code::new(582, 0x57b5_e97e_5cda_5f7f));
const ASKS: usize = 0x50E_477F;
const OPEN: usize = 0x60;
/// Both halves of a step, of the one kind and of the other, and where they ask.
const HALVES: [((usize, Code), usize); 2] = [
    (
        (0x21_7E10, Code::new(646, 0xe040_cee7_34aa_47b1)),
        0x21_7E36,
    ),
    (
        (0x50E_4B70, Code::new(627, 0x6dac_7159_eb05_ba93)),
        0x50E_4B88,
    ),
];
/// xor eax, eax; nop
const NO: &[u8] = &[0x31, 0xC0, 0x0F, 0x1F, 0x00];

/// The title's own question.
static QUESTION: AtomicUsize = AtomicUsize::new(0);

/// In place of the question in front of a step: the task is in `rsi`, its kind in `r15b`. With that step open the answer is no.
#[unsafe(naked)]
unsafe extern "system" fn left_out(_parameters: usize, _body: usize) -> u8 {
    core::arch::naked_asm!(
        "mov al, byte ptr [rsi + {open}]",
        "test r15b, r15b",
        "jnz 2f",
        "shr al, 1",
        "2:",
        "test al, 1",
        "jnz 3f",
        "xor eax, eax",
        "ret",
        "3:",
        "jmp qword ptr [rip + {question}]",
        open = const OPEN,
        question = sym QUESTION,
    )
}

/// # Safety
/// The image of this build is mapped at `base`, and no code of it runs.
unsafe fn place(base: usize) -> Result<(), (String, bool)> {
    // SAFETY: mapped, by contract.
    if !STEP
        .1
        .is(unsafe { std::slice::from_raw_parts((base + STEP.0) as *const u8, STEP.1.length()) })
    {
        return Err((format!("+{:#x} is other code", STEP.0), true));
    }
    QUESTION.store(base + LEFT_OUT, Relaxed);
    let halves = HALVES.map(|(whole, asks)| {
        (
            whole,
            [(asks, Code::of(&call_bytes(asks, LEFT_OUT)), NO)] as [Change; 1],
        )
    });
    let back = |n: usize| {
        halves[..n].iter().all(|(_, [(asks, ..)])| {
            // SAFETY: what was written there is there.
            unsafe { leonida_loader::patch(base + asks, NO, &call_bytes(*asks, LEFT_OUT)) }.is_ok()
        })
    };
    for (n, (whole, changes)) in halves.iter().enumerate() {
        // SAFETY: by contract.
        unsafe { change(base, whole, changes) }
            .map_err(|(why, as_it_was)| (why, as_it_was & back(n)))?;
    }
    // SAFETY: by contract; the call is compared, and ours takes and gives what the title's does.
    unsafe {
        leonida_loader::call_site(
            base + ASKS,
            &call_bytes(ASKS, LEFT_OUT),
            left_out as *const () as usize,
        )
    }
    .map_err(|e| (format!("+{ASKS:#x}: {e}"), back(halves.len())))
}

/// Puts all three in place. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if blake3_hex != BUILD {
        return;
    }
    if !leonida_core::switch::on_by_default("LEONIDA_NODE_STEP") {
        tracing::info!("node step: the title's own way (LEONIDA_NODE_STEP)");
        return;
    }
    // SAFETY: this exact image (its hash), mapped at `base`, and no title code runs yet.
    match unsafe { place(base) } {
        Ok(()) => tracing::info!(
            "hook: the step of an animation node that has begun also ends (LEONIDA_NODE_STEP)"
        ),
        Err((why, true)) => {
            tracing::warn!("node step: left as the title has it: {why} (LEONIDA_NODE_STEP)")
        }
        Err((why, false)) => panic!(
            "node step: {why}, and what was changed could not be taken back (LEONIDA_NODE_STEP)"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, FlowControl, Mnemonic, Register};
    use std::cell::Cell;

    /// Each of the three places calls the question and looks at `al` behind it, and the step alone calls the halves. With the player's copy at `LEONIDA_GAME_DIR`; skipped
    /// without. It is only read.
    #[test]
    fn the_three_places_ask_and_look_at_the_answer() {
        let Some(file) = leonida_core::title_code::player_copy() else {
            return;
        };
        for (whole, asks) in HALVES.into_iter().chain([(STEP, ASKS)]) {
            let code = leonida_core::title_code::in_file(&file, whole.0, whole.1.length())
                .expect("in the file");
            assert!(whole.1.is(code), "+{:#x}", whole.0);
            assert!(
                code[asks - whole.0..].starts_with(&call_bytes(asks, LEFT_OUT)),
                "+{asks:#x}"
            );
            let all: Vec<_> = Decoder::with_ip(64, code, whole.0 as u64, DecoderOptions::NONE)
                .into_iter()
                .collect();
            // (One has an answer of its own ready in between, in a register the question keeps.)
            let behind = all
                .iter()
                .skip_while(|i| i.ip() != asks as u64)
                .skip(1)
                .find(|i| i.op0_register() != Register::SIL)
                .expect("it goes on");
            assert_eq!(
                (
                    behind.mnemonic(),
                    behind.op0_register(),
                    behind.op1_register()
                ),
                (Mnemonic::Test, Register::AL, Register::AL),
                "+{asks:#x}"
            );
            assert_eq!(
                all.iter()
                    .filter(|i| i.flow_control() == FlowControl::Call
                        && i.near_branch64() == LEFT_OUT as u64)
                    .count(),
                1
            );
            if whole.0 == STEP.0 {
                for (half, _) in HALVES {
                    assert_eq!(
                        all.iter()
                            .filter(|i| i.near_branch64() == half.0 as u64)
                            .count(),
                        3,
                        "+{:#x}",
                        half.0
                    );
                }
            }
        }
    }

    thread_local! {
        /// The body is the physics'; what is below the node takes it there, and has the step wait; the node's lock, 1 while it is free; whether the halves ask.
        static FALLEN: Cell<bool> = const { Cell::new(false) };
        static FALLS: Cell<bool> = const { Cell::new(false) };
        static WAITS: Cell<bool> = const { Cell::new(false) };
        static LOCK: Cell<i32> = const { Cell::new(1) };
        static ASK: Cell<bool> = const { Cell::new(false) };
    }

    const PARAMETERS: usize = 0x11;
    const BODY: usize = 0x22;

    extern "system" fn question(parameters: usize, body: usize) -> u8 {
        assert_eq!((parameters, body), (PARAMETERS, BODY));
        FALLEN.get().into()
    }

    fn half(begins: u8) -> u8 {
        if !(ASK.get() && FALLEN.get()) {
            LOCK.set(LOCK.get() + if begins != 0 { -1 } else { 1 });
        }
        1
    }

    extern "system" fn timed(_node: usize, _time: f32, begins: u8) -> u8 {
        half(begins)
    }

    extern "system" fn untimed(_node: usize, begins: u8) {
        half(begins);
    }

    extern "system" fn below(_: usize, _: usize, _: usize, _: f32) -> u8 {
        FALLEN.set(FALLEN.get() | FALLS.get());
        WAITS.get().into()
    }

    extern "system" fn nothing(_: usize) -> u8 {
        0
    }

    extern "system" fn whose(_: usize) -> *const [usize; 2] {
        static SOMEBODY: [usize; 2] = [0; 2];
        &raw const SOMEBODY
    }

    /// The title's own step, from the player's copy, with what it calls in place of its calls: the lock after somebody fell while a step was open or ran, with the
    /// title's question and with ours.
    #[test]
    #[cfg(windows)]
    fn a_step_that_has_begun_gives_the_lock_back() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };
        let Some(file) = leonida_core::title_code::player_copy() else {
            return;
        };
        QUESTION.store(question as *const () as usize, Relaxed);
        for ours in [false, true] {
            let mut code = leonida_core::title_code::in_file(&file, STEP.0, STEP.1.length())
                .expect("in the file")
                .to_vec();
            assert!(STEP.1.is(&code));
            let all: Vec<_> =
                Decoder::with_ip(64, &code.clone(), STEP.0 as u64, DecoderOptions::NONE)
                    .into_iter()
                    .collect();
            for i in &all {
                let at = i.ip() as usize - STEP.0;
                let to = match i.near_branch64() as usize {
                    LEFT_OUT => {
                        if ours {
                            left_out as *const () as usize
                        } else {
                            question as *const () as usize
                        }
                    }
                    0x21_7E10 => timed as *const () as usize,
                    0x50E_4B70 => untimed as *const () as usize,
                    0x50E_49F0 => below as *const () as usize,
                    0x4E2_8F80 => whose as *const () as usize,
                    _ => continue,
                };
                let by = (code.len() - at - 5) as i32;
                code[at + 1..at + 5].copy_from_slice(&by.to_le_bytes());
                code.extend([&[0x48, 0xB8][..], &to.to_le_bytes(), &[0xFF, 0xE0]].concat());
            }
            // (One byte of the title's data, which says the place of a row: 0 here.)
            let row = all
                .iter()
                .find(|i| i.mnemonic() == Mnemonic::Movzx && i.is_ip_rel_memory_operand())
                .expect("it reads the row");
            let next = row.next_ip() as usize - STEP.0;
            let by = (code.len() - next) as i32;
            code[next - 4..next].copy_from_slice(&by.to_le_bytes());
            code.push(0);
            // SAFETY: a page of the test's own, with a whole function whose calls lead to the ones above.
            let (page, step) = unsafe {
                let page = VirtualAlloc(
                    std::ptr::null(),
                    code.len(),
                    MEM_COMMIT | MEM_RESERVE,
                    PAGE_EXECUTE_READWRITE,
                );
                assert!(!page.is_null());
                std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast(), code.len());
                (
                    page,
                    std::mem::transmute::<
                        *mut core::ffi::c_void,
                        unsafe extern "system" fn(*mut u64, *const f32, u8) -> u8,
                    >(page),
                )
            };
            let methods = [nothing as *const () as usize as u64; 8];
            let node = [
                methods.as_ptr() as u64,
                0,
                0,
                0,
                PARAMETERS as u64,
                BODY as u64,
            ];
            let rows = [0u64; 0x20];
            let owner: [u64; 0x14] = std::array::from_fn(|n| {
                if n == 0x98 / 8 {
                    rows.as_ptr() as u64
                } else {
                    0
                }
            });
            let time = [0.5_f32; 4];
            for kind in [0_u8, 1] {
                let mut task = [0u64; 0x10];
                (task[0x38 / 8], task[0x50 / 8], task[OPEN / 8]) =
                    (owner.as_ptr() as u64, node.as_ptr() as u64, 0b11);
                let mut visit = |falls: bool, waits: bool| {
                    (FALLS.set(falls), WAITS.set(waits));
                    // SAFETY: as above, with all it reads.
                    let done = unsafe { step(task.as_mut_ptr(), time.as_ptr(), kind) };
                    (done != 0, LOCK.get())
                };
                let begin = || (FALLEN.set(false), LOCK.set(1), ASK.set(!ours));
                let free = i32::from(ours);
                // Nobody falls: a step at once, and one that waits.
                begin();
                assert_eq!(
                    [visit(false, false), visit(false, true), visit(false, false)],
                    [(true, 1), (false, 0), (true, 1)],
                    "kind {kind}, ours {ours}"
                );
                // Somebody falls while it waits.
                begin();
                assert_eq!(visit(false, true), (false, 0));
                FALLEN.set(true);
                assert_eq!(
                    visit(false, false),
                    (true, free),
                    "kind {kind}, ours {ours}"
                );
                // (What the title left open is closed by hand for the next.)
                begin();
                task_closed(&mut visit, ours);
                // And while it runs without a wait.
                begin();
                assert_eq!(visit(true, false), (true, free), "kind {kind}, ours {ours}");
                // Who has fallen before is left out.
                (LOCK.set(1), FALLEN.set(true));
                assert_eq!(visit(false, false), (true, 1));
            }
            // SAFETY: the page from above.
            unsafe { VirtualFree(page, 0, MEM_RELEASE) };
        }
    }

    /// Ends the step the title's own way left open, if it did.
    fn task_closed(visit: &mut impl FnMut(bool, bool) -> (bool, i32), ours: bool) {
        if !ours {
            assert_eq!(visit(false, false), (true, 2));
        }
    }
}
