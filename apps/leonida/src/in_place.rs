//! Seven small changes of the title's own code that need nothing of ours while a picture is made. Each stands in the bytes it replaces or at a call,
//! is compared first, and has a switch; what is not the code known here stays as it is.
//!
//! - **The lists of batches are filled with plain stores** (`LEONIDA_BATCH_FILL`). For each batch the card sorts out the title writes one number many times,
//!   eight at once through a mask, also where the mask lets all through. On an AMD processor such a store is some forty steps, and the list lies in the
//!   card's memory. Plain stores write the same numbers at the same places, in the bytes of the old loop.
//! - **So are the lamps of each slice of the depth** (`LEONIDA_LAMP_SLICES`), on AMD's processors from Zen to Zen 4 alone, which are the ones slow at a store
//!   through a mask. For each lamp on the screen the job that lights the picture writes its number into the first and the last lamp of every slice it reaches,
//!   two such stores for eight slices.
//! - **Two flags of a sound are read with an instruction every processor has** (`LEONIDA_SOUND_FLAGS`). The title copies a byte beside itself with
//!   `insertq`, which Intel's processors lack. The loader makes such an instruction a call when it first faults, by one exchange of the sixteen bytes around
//!   it. These two lie across two such blocks: they faulted each time, for each sound.
//! - **A file that is open has a block of its own** (`LEONIDA_FILE_BLOCKS`). The title has sixteen of them for the files it reads through a buffer, and
//!   stops itself (`int3`) at a seventeenth.
//! - **The queue that makes pipelines and opens files has more threads on a PC with the cores for them** (`LEONIDA_QUEUE_THREADS`). The title starts five:
//!   here the PC's logical processors less two, eight at the most, which is as many as its tables have room for.
//!
//! - **A worker looks for jobs of the others after it says that it sleeps** (`LEONIDA_SLEEP_MARK`). The title's workers have pools, and those of one help
//!   another. One with nothing to do looks into the pool it helps, says that it sleeps, looks into its own once more and waits. Who gives a pool a job wakes
//!   those alone that say so: a job that came to the other pool between the look and the word woke nobody, and lay there while the worker slept. The word
//!   now comes before both looks.
//! - **An asset that is taken apart does not end the game** (`LEONIDA_ASSET_STOP`). The title stops itself (`int3`) first thing when the last user of one kind
//!   of asset lets go of it, though all that has to be put away then is written right behind the stop. A player's game ended there. It goes on now.
//!
//! From GPL-3.0-or-later ports (README).

use std::alloc::{Layout, alloc, dealloc};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use leonida_core::title_code::Code;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// The loop with what comes before it and its way out, whole.
const FILL_AROUND: [(usize, Code); 3] = [
    (0x25d_8888, Code::new(58, 0x5bbd_69ce_b537_78c3)),
    (0x25d_88c2, Code::new(61, 0xd88b_1d47_d6f7_58e5)),
    (0x25d_88ff, Code::new(38, 0x0679_d4e0_7bc6_9f1b)),
];
/// Its first instructions, whole ones, over which the new one is written. No branch leads to the others.
const FILL: (usize, Code) = (0x25d_88cd, Code::new(50, 0xba6f_1cf4_7997_bfe9));
/// The number stands eight times in `ymm0`; how many are wanted (one at the least) in `rcx`, where to in `r14`, 0 in `rax`. Eight at a time while eight are
/// left, then one by one, upwards, and none past the last. `rax`, `rdx` and the flags change, as in the title's. Both ways out lead behind the title's loop, 88 bytes
/// from here.
const PLAIN_FILL: [u8; 50] = {
    let new = [
        0x48, 0x89, 0xca, // mov rdx, rcx
        0x48, 0x83, 0xe2, 0xf8, // and rdx, -8
        0x74, 0x0f, // je the rest
        0xc4, 0xc1, 0x7e, 0x7f, 0x04, 0x86, // eight: vmovdqu [r14+rax*4], ymm0
        0x48, 0x83, 0xc0, 0x08, // add rax, 8
        0x48, 0x39, 0xd0, // cmp rax, rdx
        0x75, 0xf1, // jne eight
        0x48, 0x39, 0xc8, // the rest: cmp rax, rcx
        0x74, 0x3b, // je the end
        0xc4, 0xc1, 0x79, 0x7e, 0x04, 0x86, // one: vmovd [r14+rax*4], xmm0
        0x48, 0xff, 0xc0, // inc rax
        0x48, 0x39, 0xc8, // cmp rax, rcx
        0x75, 0xf2, // jne one
        0xeb, 0x2b, // jmp the end
    ];
    // (Behind it nothing is executed.)
    let (mut all, mut i) = ([0xcc; 50], 0);
    while i < new.len() {
        all[i] = new[i];
        i += 1;
    }
    all
};

/// What sets the loop over the slices up, and the loop, whole. Nothing enters it but at the first instruction, its own last branch aside.
const LAMPS: (usize, Code) = (0x16c_892e, Code::new(163, 0x12de_2362_8c11_364a));
/// `rcx` and `rdx`: the last slice and the first, 0 to 1023 and in this order. `rbp`: 128 bytes into the table of the first lamps, on the thread's own stack, which
/// that of the last ones follows. `r13d`: the lamp. From eight slices on the last eight are worked out before anything is stored and stored after everything else:
/// some of them are done twice, with the same outcome, and nothing is read right after half of it was written.
///
/// It leaves something else in `rax`, `r8`, `r9`, `ymm1` to `ymm3` and the flags than the title's loop does. The title sets `rax` before it reads it; the call
/// that follows sets `r8` and `r9`, and `vzeroupper` stands in front of that.
const PLAIN_LAMPS: [u8; 163] = {
    let new = [
        0x45, 0x31, 0xc0, // xor r8d, r8d
        0x48, 0x29, 0xd1, // sub rcx, rdx
        0x49, 0x89, 0xc9, // mov r9, rcx: how many slices less one
        0x48, 0x8d, 0x8c, 0x95, 0x80, 0x0f, 0x00, 0x00, // lea rcx, [rbp+rdx*4+0xf80]: the last lamps
        0x48, 0x8d, 0x54, 0x95, 0x80, // lea rdx, [rbp+rdx*4-0x80]: the first lamps
        0xc4, 0xc1, 0x79, 0x6e, 0xc5, // vmovd xmm0, r13d
        0xc4, 0xe2, 0x7d, 0x58, 0xc0, // vpbroadcastd ymm0, xmm0
        0x49, 0x83, 0xe9, 0x07, // sub r9, 7: where the last eight begin
        0x72, 0x40, // jb fewer
        0xc4, 0xa2, 0x7d, 0x39, 0x0c, 0x8a, // vpminsd ymm1, ymm0, [rdx+r9*4]
        0xc4, 0xa2, 0x7d, 0x3d, 0x14, 0x89, // vpmaxsd ymm2, ymm0, [rcx+r9*4]
        0x4d, 0x39, 0xc8, // cmp r8, r9
        0x73, 0x21, // jae the last
        0xc4, 0xa2, 0x7d, 0x39, 0x1c, 0x82, // eight: vpminsd ymm3, ymm0, [rdx+r8*4]
        0xc4, 0xa1, 0x7e, 0x7f, 0x1c, 0x82, // vmovdqu [rdx+r8*4], ymm3
        0xc4, 0xa2, 0x7d, 0x3d, 0x1c, 0x81, // vpmaxsd ymm3, ymm0, [rcx+r8*4]
        0xc4, 0xa1, 0x7e, 0x7f, 0x1c, 0x81, // vmovdqu [rcx+r8*4], ymm3
        0x49, 0x83, 0xc0, 0x08, // add r8, 8
        0x4d, 0x39, 0xc8, // cmp r8, r9
        0x72, 0xdf, // jb eight
        0xc4, 0xa1, 0x7e, 0x7f, 0x0c, 0x8a, // the last: vmovdqu [rdx+r9*4], ymm1
        0xc4, 0xa1, 0x7e, 0x7f, 0x14, 0x89, // vmovdqu [rcx+r9*4], ymm2
        0xeb, 0x3d, // jmp the end
        0x49, 0x83, 0xc1, 0x08, // fewer: add r9, 8: how many
        0xc4, 0xa1, 0x79, 0x6e, 0x1c, 0x82, // one: vmovd xmm3, [rdx+r8*4]
        0xc4, 0xe2, 0x61, 0x39, 0xd8, // vpminsd xmm3, xmm3, xmm0
        0xc4, 0xa1, 0x79, 0x7e, 0x1c, 0x82, // vmovd [rdx+r8*4], xmm3
        0xc4, 0xa1, 0x79, 0x6e, 0x1c, 0x81, // vmovd xmm3, [rcx+r8*4]
        0xc4, 0xe2, 0x61, 0x3d, 0xd8, // vpmaxsd xmm3, xmm3, xmm0
        0xc4, 0xa1, 0x79, 0x7e, 0x1c, 0x81, // vmovd [rcx+r8*4], xmm3
        0x49, 0xff, 0xc0, // inc r8
        0x4d, 0x39, 0xc8, // cmp r8, r9
        0x72, 0xd6, // jb one
        0xeb, 0x0d, // jmp the end
    ];
    // (Behind it nothing is executed.)
    let (mut all, mut i) = ([0xcc; 163], 0);
    while i < new.len() {
        all[i] = new[i];
        i += 1;
    }
    all
};

/// The two places with what each does next, and the mask both then take, which keeps nothing but bits of the first two bytes.
const FLAGS_AROUND: [(usize, Code); 3] = [
    (0x43d_440e, Code::new(19, 0x47ed_4193_396e_ee0e)),
    (0x43d_491b, Code::new(19, 0x85d3_1251_181d_728f)),
    (0x617_d4f0, Code::new(16, 0x9e87_6294_c84f_a3fb)),
];
/// `insertq xmm0, xmm0, 8, 8`: the second byte becomes the first.
const FLAG_COPY: Code = Code::new(6, 0xfab4_dd56_bde5_9266);
/// `vpunpcklbw xmm0, xmm0, xmm0`, every low byte twice, and a no-op of two bytes.
const PLAIN_COPY: [u8; 6] = [0xc5, 0xf9, 0x60, 0xc0, 0x66, 0x90];

/// The calls that take a block for a file and give it back, and what they call.
const TAKE_AT: (usize, Code) = (0x15d_bed3, Code::new(5, 0xb48c_5900_0d2c_6a0f));
const GIVE_AT: (usize, Code) = (0x9d_f7c3, Code::new(5, 0x7d5b_0fb0_6dc6_7392));
const TAKES: usize = 0x13_77e0;
const GIVES: usize = 0x4ea_5b80;
/// The bytes of a block: 64 KiB of the file, and what belongs to it.
const BLOCK: usize = 0x1_0030;
/// In front of a block of ours, on the boundary the title's have.
const FRONT: usize = 16;
const OURS: u64 = 0x6b63_6f6c_6245_4c46;

/// What the title starts the queue with: its threads are the second number.
const QUEUE: (usize, Code) = (0x618_8d40, Code::new(24, 0x3d0c_f575_d7e4_8834));
const QUEUE_THREADS: (usize, u32) = (QUEUE.0 + 4, 5);
/// So many the title's tables have room for, and so many of the PC's are left to its other threads.
const THREADS_MOST: usize = 8;
const LEFT_FREE: usize = 2;

/// Where a worker without a job looks into the pool it helps (`[rdi+30h]`), says that it sleeps (`[rsi+10h]`, 0) and looks into its own (`rdi`).
const SLEEP: (usize, Code) = (0x221_c381, Code::new(51, 0x8eb0_7954_7f26_158c));
/// The same instructions with the word first. What is found in the other pool goes on as what the last look finds: the worker says that it is awake.
const SAYS_IT_FIRST: [u8; 51] = [
    0x31, 0xc0, 0x87, 0x46, 0x10, // xor eax, eax; xchg [rsi+10h], eax
    0x48, 0x8b, 0x4f, 0x30, 0x48, 0x85, 0xc9, 0x74, 0x0e, // mov rcx, [rdi+30h]; test rcx, rcx; je the own pool
    0xe8, 0x5c, 0x16, 0xb8, 0x02, 0x48, 0x85, 0xc0, 0x0f, 0x85, 0x0d, 0x00, 0x00, 0x00, // call the look; test rax, rax; jne found
    0x48, 0x89, 0xf9, 0xe8, 0x4b, 0x16, 0xb8, 0x02, 0x48, 0x85, 0xc0, 0x74, 0x0f, // the own pool: mov rcx, rdi; call; test rax, rax; je the wait
    0x48, 0x89, 0xc3, 0xc7, 0x46, 0x10, 0x01, 0x00, 0x00, 0x00, // found: mov rbx, rax; mov dword [rsi+10h], 1
];
/// What puts away what such an asset holds, whole, and where the stop stands in it: behind the two instructions that open its frame.
const PUTS_AWAY: (usize, Code) = (0x3ed_2610, Code::new(133, 0xbe39_3462_0276_1ad0));
const STOPS: usize = PUTS_AWAY.0 + 5;

/// What both looks call: a job of a pool, or nothing.
#[cfg(test)]
const LOOKS: usize = 0x4d9_d9f0;

static TITLE_TAKES: AtomicUsize = AtomicUsize::new(0);
static TITLE_GIVES: AtomicUsize = AtomicUsize::new(0);

fn block() -> Layout {
    Layout::from_size_align(FRONT + BLOCK, FRONT).expect("a small power of two")
}

/// In place of the title's take, with its arguments: the list, and the bytes of one.
///
/// # Safety
/// Called by the title alone, under its lock.
unsafe extern "system" fn take(list: usize, size: usize) -> *mut u8 {
    // SAFETY: a layout with bytes; the first of them are ours to write.
    let own = if size == BLOCK { unsafe { alloc(block()) } } else { std::ptr::null_mut() };
    if own.is_null() {
        // SAFETY: the title's own, with what it was called with; stored before the call led here.
        let title: unsafe extern "system" fn(usize, usize) -> *mut u8 = unsafe { std::mem::transmute(TITLE_TAKES.load(Relaxed)) };
        // SAFETY: as above.
        return unsafe { title(list, size) };
    }
    // SAFETY: inside the allocation.
    unsafe {
        own.cast::<u64>().write(OURS);
        own.add(FRONT)
    }
}

/// In place of the title's giving back, with its arguments: the list and the block.
///
/// # Safety
/// As [`take`]; `given` is one that gave.
unsafe extern "system" fn give(list: usize, given: *mut u8) {
    // SAFETY: ours have this in front; the title's lie in one piece of memory of its own, with its own numbers before each.
    unsafe {
        let own = given.sub(FRONT);
        if own.cast::<u64>().read() == OURS {
            own.cast::<u64>().write(0);
            return dealloc(own, block());
        }
        let title: unsafe extern "system" fn(usize, *mut u8) = std::mem::transmute(TITLE_GIVES.load(Relaxed));
        title(list, given);
    }
}

/// The threads of the queue on a PC with so many logical processors.
fn threads(logical: usize) -> u32 {
    logical.saturating_sub(LEFT_FREE).clamp(QUEUE_THREADS.1 as usize, THREADS_MOST) as u32
}

/// Whether all of `around` is there.
///
/// # Safety
/// `base` is where the program of [`BUILD`] is mapped.
unsafe fn there(base: usize, around: &[(usize, Code)]) -> Result<(), String> {
    // SAFETY: by the contract.
    match around.iter().find(|(at, code)| unsafe { code.read(base + at) }.is_none()) {
        Some((at, _)) => Err(format!("title+{at:#x} is not the code known here")),
        None => Ok(()),
    }
}

/// # Safety
/// As [`there`], and none of the program's code runs yet. The same for those below.
unsafe fn plain_fill(base: usize) -> Result<String, String> {
    // SAFETY: by the contract; whole instructions, entered at the first alone.
    unsafe {
        there(base, &FILL_AROUND)?;
        leonida_loader::patch(base + FILL.0, &FILL.1, &PLAIN_FILL).map_err(|e| e.to_string())?;
    }
    Ok("the lists of batches are filled with plain stores".into())
}

/// Whether a processor is slow at stores through a mask: AMD's families 17h (Zen to Zen 2) and 19h (Zen 3 to Zen 4). `signature`: EAX of leaf 1.
fn slow_at_masks(maker: &[u8; 12], signature: u32) -> bool {
    let family = match signature >> 8 & 0xf {
        0xf => 0xf + (signature >> 20 & 0xff),
        family => family,
    };
    maker == b"AuthenticAMD" && matches!(family, 0x17 | 0x19)
}

/// Whether this one is.
fn slow_here() -> bool {
    let said = std::arch::x86_64::__cpuid(0);
    let mut maker = [0; 12];
    for (to, word) in maker.chunks_mut(4).zip([said.ebx, said.edx, said.ecx]) {
        to.copy_from_slice(&word.to_le_bytes());
    }
    said.eax >= 1 && slow_at_masks(&maker, std::arch::x86_64::__cpuid(1).eax)
}

unsafe fn plain_lamps(base: usize) -> Result<String, String> {
    if !slow_here() {
        return Ok("the lamps of each slice are stored as the title has it: this processor is fast at it".into());
    }
    // SAFETY: by the contract; all of the loop and what sets it up, entered at the first instruction alone.
    unsafe { leonida_loader::patch(base + LAMPS.0, &LAMPS.1, &PLAIN_LAMPS) }.map_err(|e| e.to_string())?;
    Ok("the lamps of each slice are stored with plain stores".into())
}

unsafe fn plain_flags(base: usize) -> Result<String, String> {
    // SAFETY: by the contract; one whole instruction each, and the next takes nothing but the two bytes that are the same.
    unsafe {
        there(base, &FLAGS_AROUND)?;
        for (at, _) in &FLAGS_AROUND[..2] {
            leonida_loader::patch(base + at, &FLAG_COPY, &PLAIN_COPY).map_err(|e| e.to_string())?;
        }
    }
    Ok("two flags of a sound are read with what every processor has".into())
}

unsafe fn own_blocks(base: usize) -> Result<String, String> {
    // SAFETY: by the contract; calls of functions with these arguments, and what stands in for them does what they do.
    unsafe {
        there(base, &[TAKE_AT, GIVE_AT])?;
        TITLE_TAKES.store(base + TAKES, Relaxed);
        TITLE_GIVES.store(base + GIVES, Relaxed);
        // The giving back first: alone it does as the title does.
        for (at, code, hook) in [(GIVE_AT.0, GIVE_AT.1, give as *const () as usize), (TAKE_AT.0, TAKE_AT.1, take as *const () as usize)] {
            let call: [u8; 5] = code.read(base + at).and_then(|c| c.try_into().ok()).ok_or("the call is gone")?;
            leonida_loader::call_site(base + at, &call, hook).map_err(|e| e.to_string())?;
        }
    }
    Ok("each file that is open has a block of its own".into())
}

unsafe fn more_threads(base: usize) -> Result<String, String> {
    let (at, title) = QUEUE_THREADS;
    // SAFETY: by the contract.
    unsafe { there(base, &[QUEUE]) }?;
    let wanted = threads(std::thread::available_parallelism().map_or(0, usize::from));
    if wanted != title {
        // SAFETY: a number the title reads once, as it starts the queue.
        unsafe { leonida_loader::patch(base + at, &title.to_le_bytes()[..], &wanted.to_le_bytes()) }.map_err(|e| e.to_string())?;
    }
    Ok(format!("the queue of pipelines and files has {wanted} threads (the title's: {title})"))
}

unsafe fn sleep_mark(base: usize) -> Result<String, String> {
    // SAFETY: by the contract; whole instructions, entered at the first alone.
    unsafe { leonida_loader::patch(base + SLEEP.0, &SLEEP.1, &SAYS_IT_FIRST) }.map_err(|e| e.to_string())?;
    Ok("a worker says that it sleeps before it looks for the others' jobs".into())
}

unsafe fn asset_stop(base: usize) -> Result<String, String> {
    // SAFETY: by the contract; one whole instruction of one byte becomes another.
    unsafe {
        there(base, &[PUTS_AWAY])?;
        leonida_loader::patch(base + STOPS, &[0xcc_u8][..], &[0x90]).map_err(|e| e.to_string())?;
    }
    Ok("an asset is put away without a stop".into())
}

type Change = unsafe fn(usize) -> Result<String, String>;
const CHANGES: [(&str, Change); 7] = [
    ("LEONIDA_BATCH_FILL", plain_fill),
    ("LEONIDA_LAMP_SLICES", plain_lamps),
    ("LEONIDA_SOUND_FLAGS", plain_flags),
    ("LEONIDA_FILE_BLOCKS", own_blocks),
    ("LEONIDA_QUEUE_THREADS", more_threads),
    ("LEONIDA_SLEEP_MARK", sleep_mark),
    ("LEONIDA_ASSET_STOP", asset_stop),
];

/// Makes all of them in the image at `base`, if it is the build they are for, but for those switched off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if blake3_hex != BUILD {
        return;
    }
    for (switch, change) in CHANGES {
        if !leonida_core::switch::on_by_default(switch) {
            tracing::info!("in place: left as the title has it ({switch})");
            continue;
        }
        // More threads open more files at once than the title has blocks for.
        if switch == "LEONIDA_QUEUE_THREADS" && TITLE_TAKES.load(Relaxed) == 0 {
            tracing::info!("in place: the queue keeps the title's threads, for its files have the title's blocks ({switch})");
            continue;
        }
        // SAFETY: this exact image (its hash), mapped at `base`; no title code runs yet.
        match unsafe { change(base) } {
            Ok(done) => tracing::info!("in place: {done} ({switch})"),
            Err(why) => tracing::warn!("in place: {switch}: {why}; it stays as it is"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs code that is given `rcx`, `rdx` and `r8`.
    fn run(code: &[u8], a: usize, b: usize, c: usize) {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};
        // SAFETY: memory of our own with code of our own, that ends with `ret` and keeps what a function has to.
        unsafe {
            let at = VirtualAlloc(std::ptr::null(), code.len(), MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
            assert!(!at.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), at.cast(), code.len());
            let f: unsafe extern "system" fn(usize, usize, usize) = std::mem::transmute(at);
            f(a, b, c);
            VirtualFree(at, 0, MEM_RELEASE);
        }
    }

    /// So many numbers and not one more, for every count around the steps of eight.
    #[test]
    fn the_plain_fill_writes_each_number_and_nothing_behind() {
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        // push r14; mov r14, rcx; mov ecx, edx; vmovd xmm0, r8d; vpbroadcastd ymm0, xmm0; xor eax, eax
        let mut code = vec![0x41, 0x56, 0x49, 0x89, 0xce, 0x89, 0xd1, 0xc4, 0xc1, 0x79, 0x6e, 0xc0, 0xc4, 0xe2, 0x7d, 0x58, 0xc0, 0x31, 0xc0];
        code.extend(PLAIN_FILL);
        code.resize(19 + 88, 0xcc);
        // vzeroupper; pop r14; ret
        code.extend([0xc5, 0xf8, 0x77, 0x41, 0x5e, 0xc3]);
        for many in 1..=70usize {
            let mut list = [0u32; 80];
            run(&code, list.as_mut_ptr() as usize, many, 0x8123_4567);
            // SAFETY: written behind the compiler's back.
            let list = unsafe { (&raw const list).read_volatile() };
            assert!(list.iter().enumerate().all(|(i, &n)| n == if i < many { 0x8123_4567 } else { 0 }), "{many}");
        }
    }

    /// So many slices of the depth there are, and what lies around the two tables in the test below.
    const SLICES: usize = 1024;
    const AROUND: usize = 16;

    /// Runs the loop over the slices at `at`, which ends with `ret`, as the title enters it: for `lamp`, over `first` to `last`, with the tables at `tables`.
    ///
    /// # Safety
    /// `at` is the title's loop or ours, and the tables have room for the slices.
    unsafe fn run_lamps(at: usize, tables: *mut u32, [first, last]: [usize; 2], lamp: u32) {
        // What the title has in four of the registers: 0 to 3, 4 to 7, the sign bits, all bits.
        let held: [u64; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 1 << 63, 1 << 63, 1 << 63, 1 << 63, !0, !0, !0, !0];
        // SAFETY: by the contract; every register the code changes is named here or put back.
        unsafe {
            std::arch::asm!(
                "push rbp",
                "mov rbp, {frame}",
                "vmovdqu ymm4, [{held}]",
                "vmovdqu ymm5, [{held} + 32]",
                "vmovdqu ymm12, [{held} + 64]",
                "vmovdqu ymm13, [{held} + 96]",
                "call {at}",
                "vzeroupper",
                "pop rbp",
                frame = in(reg) tables as usize + 0x80,
                held = in(reg) held.as_ptr(),
                at = in(reg) at,
                inout("rcx") last => _,
                inout("rdx") first => _,
                in("r13") u64::from(lamp),
                out("rax") _, out("r8") _, out("r9") _,
                out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _, out("xmm4") _, out("xmm5") _, out("xmm6") _, out("xmm7") _,
                out("xmm8") _, out("xmm9") _, out("xmm10") _, out("xmm11") _, out("xmm12") _, out("xmm13") _, out("xmm14") _, out("xmm15") _,
            );
        }
    }

    /// Code that stays in memory, with a `ret` behind it.
    fn kept(code: &[u8]) -> usize {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        // SAFETY: memory of our own, for as long as the test's process is there.
        unsafe {
            let at = VirtualAlloc(std::ptr::null(), code.len() + 1, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE).cast::<u8>();
            assert!(!at.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), at, code.len());
            at.add(code.len()).write(0xc3);
            at as usize
        }
    }

    /// Ours leaves in both tables what is to be there, and nothing around them; so does the title's, from the player's own copy (`LEONIDA_GAME_DIR`).
    #[test]
    fn each_slice_has_its_first_and_its_last_lamp_without_a_mask() {
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        let copy = leonida_core::title_code::player_copy();
        let title = copy.and_then(|file| leonida_core::title_code::in_file(&file, LAMPS.0, LAMPS.1.length()).map(kept));
        let codes: Vec<usize> = std::iter::once(kept(&PLAIN_LAMPS)).chain(title).collect();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 32) as u32
        };
        let last = SLICES - 1;
        let mut cases: Vec<[usize; 2]> = (0..70).flat_map(|many| [[0, many], [3, 3 + many], [last - many, last]]).collect();
        cases.extend([[0, last], [1, last], [0, last - 1], [517, 900]]);
        cases.extend((0..500).map(|_| [random() as usize % SLICES, random() as usize % SLICES]).map(|[a, b]| [a.min(b), a.max(b)]));
        for [first, end] in cases {
            for lamp in [0u32, 1, 200, 511] {
                // As the title begins them, as lamps before have left them, and any at all.
                for kind in 0..3 {
                    let fresh: Vec<u32> = (0..2 * (AROUND + SLICES))
                        .map(|n| match (kind, n) {
                            (_, n) if !(AROUND..AROUND + 2 * SLICES).contains(&n) => 0xa5a5_5a5a,
                            (0, n) if n < AROUND + SLICES => 0x3ff,
                            (0, _) => 0,
                            (1, _) => random() % 512,
                            _ => random(),
                        })
                        .collect();
                    let mut wanted = fresh.clone();
                    for n in AROUND + first..=AROUND + end {
                        wanted[n] = (wanted[n] as i32).min(lamp as i32) as u32;
                        wanted[SLICES + n] = (wanted[SLICES + n] as i32).max(lamp as i32) as u32;
                    }
                    for (which, &at) in codes.iter().enumerate() {
                        let mut tables = fresh.clone();
                        // SAFETY: the loops just kept, and tables with all the slices.
                        unsafe { run_lamps(at, tables.as_mut_ptr().add(AROUND), [first, end], lamp) };
                        assert!(tables == wanted, "{}, {first} to {end}, lamp {lamp}", ["ours", "the title's"][which]);
                    }
                }
            }
        }
    }

    #[test]
    fn only_zen_to_zen_4_are_slow_at_masks() {
        // 1800X, 3700X, a handheld's Zen 2, 5800X3D, 7800X3D.
        for zen in [0x0080_0f11, 0x0087_0f10, 0x0089_0f02, 0x00a2_0f12, 0x00a6_0f12] {
            assert!(slow_at_masks(b"AuthenticAMD", zen), "{zen:#x}");
            assert!(!slow_at_masks(b"GenuineIntel", zen), "{zen:#x}");
        }
        // 9800X3D and Strix Halo (Zen 5), Excavator, and Intel's 12900K, also if it said it were an AMD.
        for other in [0x00b4_0f40, 0x00b7_0f00, 0x0066_0f01, 0x0009_0672] {
            assert!(!slow_at_masks(b"AuthenticAMD", other), "{other:#x}");
        }
    }

    /// What the mask keeps is what `insertq` left there: the first byte, twice.
    #[test]
    fn the_plain_copy_has_the_first_byte_twice() {
        if !std::arch::is_x86_feature_detected!("avx") {
            return;
        }
        // vmovdqu xmm0, [rcx]; the copy; vmovdqu [rcx], xmm0; ret
        let mut code = vec![0xc5, 0xfa, 0x6f, 0x01];
        code.extend(PLAIN_COPY);
        code.extend([0xc5, 0xfa, 0x7f, 0x01, 0xc3]);
        for byte in [0u8, 0x02, 0x04, 0x06, 0xff] {
            let mut flags = [0x5au8; 16];
            flags[0] = byte;
            run(&code, flags.as_mut_ptr() as usize, 0, 0);
            // SAFETY: as above.
            assert_eq!(unsafe { (&raw const flags).cast::<[u8; 2]>().read_volatile() }, [byte; 2]);
        }
    }

    #[test]
    fn a_block_is_whole_and_goes_back_where_it_came_from() {
        static GIVEN: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "system" fn title_gives(_: usize, given: *mut u8) {
            GIVEN.store(given as usize, Relaxed);
        }
        TITLE_GIVES.store(title_gives as *const () as usize, Relaxed);
        // SAFETY: blocks of ours, and one that is not.
        unsafe {
            let blocks: Vec<_> = (0..40).map(|_| take(1, BLOCK)).collect();
            for &b in &blocks {
                assert_eq!(b as usize % 16, 0);
                b.write_bytes(0x33, BLOCK);
            }
            blocks.into_iter().for_each(|b| give(1, b));
            assert_eq!(GIVEN.load(Relaxed), 0);
            let mut title = [0u64; 8];
            let theirs = title.as_mut_ptr().add(2).cast::<u8>();
            give(1, theirs);
            assert_eq!(GIVEN.load(Relaxed), theirs as usize);
        }
    }

    #[test]
    fn the_queue_has_the_titles_threads_at_the_least_and_eight_at_the_most() {
        assert_eq!([0, 4, 7, 8, 9, 10, 32].map(threads), [5, 5, 5, 6, 7, 8, 8]);
    }

    /// Both looks still call the same, and what the first finds goes where what the second finds goes.
    #[test]
    fn the_word_comes_before_both_looks() {
        let to = |end: usize| (SLEEP.0 + end).wrapping_add_signed(i32::from_le_bytes(SAYS_IT_FIRST[end - 4..end].try_into().unwrap()) as isize);
        assert_eq!((SLEEP.1.length(), to(19), to(36)), (SAYS_IT_FIRST.len(), LOOKS, LOOKS));
        assert_eq!((to(28), 14 + usize::from(SAYS_IT_FIRST[13])), (SLEEP.0 + 41, 28), "found; the own pool");
        // (Nothing found: past the mark and five bytes more, to the wait, as before.)
        assert_eq!(41 + usize::from(SAYS_IT_FIRST[40]), SAYS_IT_FIRST.len() + 5);
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn all_of_it_is_there_in_the_players_copy() {
        use leonida_core::title_code::{in_file, player_copy};
        let Some(file) = player_copy() else { return };
        let bytes = |at: usize, len: usize| in_file(&file, at, len).expect("in the file");
        for (at, code) in FILL_AROUND.iter().chain(&FLAGS_AROUND).chain(&[FILL, LAMPS, TAKE_AT, GIVE_AT, QUEUE, SLEEP, PUTS_AWAY]) {
            assert!(code.is(bytes(*at, code.length())), "{at:#x}");
        }
        assert_eq!(FILL.0 + 88, FILL_AROUND[2].0 + FILL_AROUND[2].1.length(), "where the new loop leaves to");
        for ((at, _), calls) in [(TAKE_AT, TAKES), (GIVE_AT, GIVES)] {
            let call = bytes(at, 5);
            assert_eq!((call[0], (at + 5).wrapping_add_signed(i32::from_le_bytes(call[1..].try_into().unwrap()) as isize)), (0xe8, calls));
        }
        assert_eq!(bytes(QUEUE_THREADS.0, 4), QUEUE_THREADS.1.to_le_bytes());
        // push rsi; sub rsp, 20h; int3
        assert_eq!(bytes(PUTS_AWAY.0, 6), [0x56, 0x48, 0x83, 0xec, 0x20, 0xcc]);
    }
}
