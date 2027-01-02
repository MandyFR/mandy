//! A queued job whose object is gone is left out before its lock is taken (`LEONIDA_GONE_JOB`).
//!
//! The title's job worker takes the lock of the object a job is about, has the object do it (the second function of its table), and gives the lock back. An
//! object can be destroyed while its job still waits, and its memory used for something else. Then the call ends the game, which `LEONIDA_FAULT_GUARD` (`job`)
//! answers as it happens. But the lock lies in the same memory, and the worker takes it first: where it does not look free by then, he waits for somebody to
//! give it back, for ever. Nothing falls there, so nothing can answer. And where it does, he writes into what is somebody else's.
//!
//! So the object's table is looked at before. One in the title's image goes on as ever, and so does one in any other program's (a mod may have objects of its
//! own). With any other the worker goes on behind the place where he gives the lock back: the job is left out, and nothing of that memory is touched.
//!
//! The guard stays beside it. An object can go while the worker waits for its lock, and one whose memory holds another object of the title's looks alive.
//!
//! On by default, in both engines. No report is known to be of this: what goes wrong was read in the title's code. Adapted from a GPL-3.0-or-later port
//! (native/NOTICE.md).

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

use leonida_core::title_code::{Code, call_bytes};

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// From where the worker has the object (`r15`) to behind the giving back of its lock (`r13`, the object + 10h), and in it the call that takes it.
const WORKER: (usize, Code) = (0x27_EFA5, Code::new(0x24, 0xc99a_4c49_1aa5_b5ac));
const TAKES: usize = 0x27_EFAC;
/// `(lock)`. (Whoever stands in for it stands at its beginning, and is the one that is called.)
const LOCK: usize = 0x4B40;
/// How far the title's image goes at the least: its tables of functions are in it.
const IMAGE: usize = 0xAC0_0000;

/// Where the image is and how far it goes, the lock, and where the worker goes on without it.
static TITLE: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
static LOCKS: AtomicUsize = AtomicUsize::new(0);
static BEHIND: AtomicUsize = AtomicUsize::new(0);

/// In place of the title's lock, for this one call. For an object that is there the lock is gone to as if it had been called; for any other this does not come
/// back to where it was called, but behind it.
#[unsafe(naked)]
unsafe extern "system" fn lock_if_there(_lock: usize) {
    core::arch::naked_asm!(
        "mov rax, [rcx - 0x10]",
        "mov rdx, rax",
        "sub rdx, [rip + {title}]",
        "cmp rdx, [rip + {bytes}]",
        "jb 2f",
        // (The eight bytes above the return address are for whoever is called.)
        "mov [rsp + 8], rcx",
        "sub rsp, 0x28",
        "mov rcx, rax",
        "call {gone}",
        "add rsp, 0x28",
        "mov rcx, [rsp + 8]",
        "test al, al",
        "jnz 3f",
        "2:",
        "jmp [rip + {lock}]",
        "3:",
        "mov rax, [rip + {behind}]",
        "mov [rsp], rax",
        "ret",
        title = sym TITLE,
        bytes = sym BYTES,
        gone = sym is_gone,
        lock = sym LOCKS,
        behind = sym BEHIND,
    )
}

/// Whether what an object has for its table, and is none of the title's, is in no program at all.
extern "system" fn is_gone(table: usize) -> u8 {
    static LEFT_OUT: AtomicU64 = AtomicU64::new(0);
    if in_a_program(table) {
        return 0;
    }
    let n = LEFT_OUT.fetch_add(1, Relaxed) + 1;
    if n.is_power_of_two() {
        tracing::warn!(
            "gone job: a queued job's object was destroyed before its turn, and the job is left out: {n} times so far ({table:#x} is no table)"
        );
    }
    1
}

fn in_a_program(at: usize) -> bool {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_IMAGE, MEMORY_BASIC_INFORMATION, VirtualQuery,
    };
    // SAFETY: zeroed is a valid one; Windows says what it knows of the address, which need not be one.
    unsafe {
        let mut about: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        VirtualQuery(at as *const _, &mut about, size_of_val(&about)) != 0
            && (about.State, about.Type) == (MEM_COMMIT, MEM_IMAGE)
    }
}

/// # Safety
/// The image of this build is mapped at `base`, and no code of it runs.
unsafe fn place(base: usize) -> Result<(), String> {
    let (at, code) = WORKER;
    // SAFETY: mapped, by contract.
    if !code.is(unsafe { std::slice::from_raw_parts((base + at) as *const u8, code.length()) }) {
        return Err(format!("+{at:#x} is other code"));
    }
    for (what, is) in [
        (&TITLE, base),
        (&BYTES, IMAGE),
        (&LOCKS, base + LOCK),
        (&BEHIND, base + at + code.length()),
    ] {
        what.store(is, Relaxed);
    }
    // SAFETY: by contract; the call is compared, and ours takes what the title's does and leaves the same behind.
    unsafe {
        leonida_loader::call_site(
            base + TAKES,
            &call_bytes(TAKES, LOCK),
            lock_if_there as *const () as usize,
        )
    }
    .map_err(|e| format!("+{TAKES:#x}: {e}"))
}

/// Puts it in place. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if blake3_hex != BUILD {
        return;
    }
    if !leonida_core::switch::on_by_default("LEONIDA_GONE_JOB") {
        tracing::info!("gone job: the title's own way (LEONIDA_GONE_JOB)");
        return;
    }
    // SAFETY: this exact image (its hash), mapped at `base`, and no title code runs yet.
    match unsafe { place(base) } {
        Ok(()) => {
            tracing::info!("hook: a queued job whose object is gone is left out (LEONIDA_GONE_JOB)")
        }
        Err(why) => tracing::warn!("gone job: left as the title has it: {why} (LEONIDA_GONE_JOB)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, Mnemonic, Register};
    use std::cell::{Cell, RefCell};

    /// What gives the lock back.
    const UNLOCK: usize = 0x4D9_DAB0;

    /// The title's own code, in the player's copy at `LEONIDA_GAME_DIR` (skipped without, and only read): the lock is the object's, 10h bytes into it, and behind
    /// the piece nothing of the object is used any more before the worker has the next.
    #[test]
    fn the_piece_takes_the_objects_lock_and_gives_it_back() {
        let Some(file) = leonida_core::title_code::player_copy() else {
            return;
        };
        let (at, code) = WORKER;
        let found =
            leonida_core::title_code::in_file(&file, at, code.length()).expect("in the file");
        assert!(code.is(found));
        let all: Vec<_> = Decoder::with_ip(64, found, at as u64, DecoderOptions::NONE)
            .into_iter()
            .collect();
        let (first, last) = (all[0], all[all.len() - 1]);
        assert_eq!(
            (
                first.mnemonic(),
                first.op0_register(),
                first.memory_base(),
                first.memory_displacement64()
            ),
            (Mnemonic::Lea, Register::R13, Register::R15, 0x10)
        );
        assert_eq!(
            (last.near_branch64() as usize, last.next_ip() as usize),
            (UNLOCK, at + code.length())
        );
        let takes = all
            .iter()
            .find(|i| i.ip() as usize == TAKES)
            .expect("the call");
        assert_eq!(
            (takes.mnemonic(), takes.near_branch64() as usize),
            (Mnemonic::Call, LOCK)
        );
    }

    thread_local! {
        static DONE: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
        static OBJECT: Cell<usize> = const { Cell::new(0) };
    }
    fn did(what: &'static str, with: usize, behind: usize) {
        let what = if with == OBJECT.get() + behind {
            what
        } else {
            "something else"
        };
        DONE.with_borrow_mut(|done| done.push(what));
    }
    extern "system" fn locks(lock: usize) {
        did("lock", lock, 0x10);
    }
    extern "system" fn unlocks(lock: usize) {
        did("unlock", lock, 0x10);
    }
    extern "system" fn does(object: usize) {
        did("job", object, 0);
    }

    /// Goes to `at` with the object in `r15`, as the worker does.
    #[unsafe(naked)]
    extern "system" fn work(_object: *const Object, _at: usize) {
        core::arch::naked_asm!(
            "push r15",
            "push r13",
            "sub rsp, 0x28",
            "mov r15, rcx",
            "jmp rdx"
        )
    }

    /// Its table, and its kind: one of 3 is not called.
    #[repr(C)]
    struct Object {
        table: usize,
        other: u32,
        kind: u32,
        lock: [u64; 4],
    }

    /// The title's own piece of the worker, with what it calls in place of its calls: with the title's way the lock in memory that is no object's any more is taken,
    /// with ours it is not, and everybody who is there has his job done.
    #[test]
    fn a_job_whose_object_is_gone_leaves_its_memory_alone() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc,
        };
        #[repr(C)]
        struct Table(usize, extern "system" fn(usize));
        static OURS: Table = Table(0, does);
        let Some(file) = leonida_core::title_code::player_copy() else {
            return;
        };
        let (at, code) = WORKER;
        // SAFETY: an image of which the pages that are used alone are there, nobody else's; kept for good.
        let base =
            unsafe { VirtualAlloc(std::ptr::null(), IMAGE, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        let put = |at: usize, bytes: &[u8]| {
            // SAFETY: as above.
            unsafe {
                assert!(
                    !VirtualAlloc(
                        ((base + at) & !0xFFF) as *const _,
                        0x1000,
                        MEM_COMMIT,
                        PAGE_EXECUTE_READWRITE
                    )
                    .is_null()
                );
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), (base + at) as *mut u8, bytes.len());
            }
        };
        let jump = |to: usize| [&[0x48, 0xB8][..], &to.to_le_bytes(), &[0xFF, 0xE0]].concat();
        put(
            at,
            leonida_core::title_code::in_file(&file, at, code.length()).expect("in the file"),
        );
        put(
            at + code.length(),
            &[0x48, 0x83, 0xC4, 0x28, 0x41, 0x5D, 0x41, 0x5F, 0xC3],
        ); // add rsp, 28h; pop r13; pop r15; ret
        put(LOCK, &jump(locks as *const () as usize));
        put(UNLOCK, &jump(unlocks as *const () as usize));
        // A table in the image, one in this program, and what is left of one: nothing, a part of something else, a number that is no address.
        put(
            0x600_0000,
            &[
                0usize.to_le_bytes(),
                (does as *const () as usize).to_le_bytes(),
            ]
            .concat(),
        );
        let (titles, mods) = (base + 0x600_0000, &raw const OURS as usize);
        let somebodys = Box::new([0usize, does as *const () as usize]);
        let gone = [0, somebodys.as_ptr() as usize, 0x1000_0170_0E05_E7A0];
        let done = |table: usize, kind: u32| {
            let object = Object {
                table,
                other: 0,
                kind,
                lock: [0; 4],
            };
            OBJECT.set(&raw const object as usize);
            work(&object, base + at);
            DONE.take()
        };
        assert_eq!(done(titles, 0), ["lock", "job", "unlock"]);
        // (Of kind 3, or the title would call what is not there.)
        assert!(
            gone.iter()
                .all(|&table| done(table, 3) == ["lock", "unlock"]),
            "the title's way"
        );
        // SAFETY: the image above, of which nothing runs.
        unsafe { place(base) }.unwrap();
        for table in [titles, mods] {
            assert_eq!(done(table, 0), ["lock", "job", "unlock"], "{table:#x}");
            assert_eq!(done(table, 3), ["lock", "unlock"], "{table:#x}");
        }
        // (Kind 3 first: with the title's way it would be seen here, and not as the end of this program.)
        for table in gone {
            assert!(
                [3, 0].iter().all(|&kind| done(table, kind).is_empty()),
                "{table:#x}"
            );
        }
        // Once more: it is other code now.
        // SAFETY: as above.
        assert!(unsafe { place(base) }.is_err_and(|why| why.contains("+0x27efa5")));
    }
}
