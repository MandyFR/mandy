//! Room for more jobs than the title's pool has (`leonida_game::hooks::SpareJobs`, `LEONIDA_SPARE_JOBS`).
//!
//! What the title hands to its workers it takes from a pool of a fixed count, and a job goes back once a worker has done
//! it. Where the pool is empty the thread that wants one waits, up to 10,000 looks, and then the title stops itself.
//! Workers want jobs too: one that ends a task of the crowd's hands on what is left to clean up. With the pool empty all
//! of them come to wait there, nobody is left to do a job, and none ever goes back: the picture stands, then the game
//! ends. More processors than the console's and more frames a second bring it on.
//!
//! With the pool empty the job is now one of [`COUNT`] of the layer's, and goes back to them when it is done. The pool
//! itself is taken from and given to by the title's own code, as before. A caller that wants the job's number in the pool
//! as well (none in the title's code) waits as before, and so do all once the layer's are taken too.
//!
//! On by default: it only stands in for that wait. `LEONIDA_SPARE_JOBS=0` (or `off`) leaves the title's code. Nothing is
//! placed unless all the code the table names is there.
//!
//! Adapted from a GPL-3.0-or-later port (README): what is wrong, and where; the rest was written here.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use leonida_game::hooks::SpareJobs;

const COUNT: usize = 16_384;
/// A job's place, on a cache line of its own as the pool's are.
const PLACE: usize = SpareJobs::JOB.next_multiple_of(64);

/// Where the title's pool is named.
static POOL: AtomicUsize = AtomicUsize::new(0);
/// The first place, once a job was wanted; 0 before.
static FIRST: AtomicUsize = AtomicUsize::new(0);
/// Jobs handed out.
static LENT: AtomicU64 = AtomicU64::new(0);

/// Those that came back, and how many were ever taken from the end.
struct Places {
    back: Vec<u32>,
    used: usize,
}

static PLACES: Mutex<Places> = Mutex::new(Places { back: Vec::new(), used: 0 });

fn places() -> MutexGuard<'static, Places> {
    PLACES.lock().unwrap_or_else(|e| e.into_inner())
}

impl Places {
    fn take(&mut self) -> Option<usize> {
        if let Some(place) = self.back.pop() {
            return Some(place as usize);
        }
        (self.used < COUNT).then(|| {
            self.used += 1;
            self.used - 1
        })
    }
}

/// A job of ours for the title, whose pool is `pool`: 0 with none left, or a job of other bytes than the known ones.
unsafe extern "system" fn lend(pool: *const u8) -> usize {
    // SAFETY: the title's pool, whose jobs' bytes are a word of it.
    let stride = unsafe { pool.add(SpareJobs::STRIDE).cast::<u32>().read() } as usize;
    if stride > PLACE {
        return 0;
    }
    let mut places = places();
    let mut first = FIRST.load(Ordering::Acquire);
    if first == 0 {
        // (Zeroed memory of this size comes from the system untouched: only the places used are ever in RAM.)
        let room = std::alloc::Layout::from_size_align(COUNT * PLACE, 64).expect("a plain layout");
        // SAFETY: not of size 0.
        first = unsafe { std::alloc::alloc_zeroed(room) } as usize;
        if first == 0 {
            return 0;
        }
        FIRST.store(first, Ordering::Release);
    }
    let Some(place) = places.take() else { return 0 };
    LENT.fetch_add(1, Ordering::Relaxed);
    first + place * PLACE
}

/// A job is done: whether it was one of ours, which is then free again.
extern "system" fn take_back(job: usize) -> bool {
    let first = FIRST.load(Ordering::Acquire);
    if first == 0 || !(first..first + COUNT * PLACE).contains(&job) {
        return false;
    }
    places().back.push(((job - first) / PLACE) as u32);
    true
}

/// Where the title begins to wait for a job, in place of `mov [rsp + 0x28], r14`. The pool is in `r12`, the request in
/// `rsi`; with a job of ours in `rbx` the title goes on behind its wait. It has its stack on 16 bytes here, and nothing
/// in the registers a call may change.
#[unsafe(naked)]
unsafe extern "system" fn wanted() {
    core::arch::naked_asm!(
        "test byte ptr [rsi + 8], {numbered}",
        "jnz 2f",
        "sub rsp, 0x28",
        "mov rcx, r12",
        "call {lend}",
        "add rsp, 0x28",
        "test rax, rax",
        "jz 2f",
        "mov rbx, rax",
        "add qword ptr [rsp], {taken}",
        "ret",
        "2:",
        "mov qword ptr [rsp + 0x30], r14", // (its own place, behind this call's way back)
        "ret",
        numbered = const SpareJobs::NUMBERED,
        lend = sym lend,
        taken = const TAKEN,
    )
}

/// Where the title gives the job in `rsi` back, in place of the load of its pool into `rcx`. One of ours never was in
/// the pool: the title goes on behind it. Every register a call may change is as it was but `rcx`, which the instruction
/// itself writes.
#[unsafe(naked)]
unsafe extern "system" fn done() {
    core::arch::naked_asm!(
        "sub rsp, 0xb8",
        "mov qword ptr [rsp + 0x20], rax",
        "mov qword ptr [rsp + 0x28], rdx",
        "mov qword ptr [rsp + 0x30], r8",
        "mov qword ptr [rsp + 0x38], r9",
        "mov qword ptr [rsp + 0x40], r10",
        "mov qword ptr [rsp + 0x48], r11",
        "movups xmmword ptr [rsp + 0x50], xmm0",
        "movups xmmword ptr [rsp + 0x60], xmm1",
        "movups xmmword ptr [rsp + 0x70], xmm2",
        "movups xmmword ptr [rsp + 0x80], xmm3",
        "movups xmmword ptr [rsp + 0x90], xmm4",
        "movups xmmword ptr [rsp + 0xa0], xmm5",
        "mov rcx, rsi",
        "call {take_back}",
        "mov ecx, eax",
        "mov rax, qword ptr [rsp + 0x20]",
        "mov rdx, qword ptr [rsp + 0x28]",
        "mov r8, qword ptr [rsp + 0x30]",
        "mov r9, qword ptr [rsp + 0x38]",
        "mov r10, qword ptr [rsp + 0x40]",
        "mov r11, qword ptr [rsp + 0x48]",
        "movups xmm0, xmmword ptr [rsp + 0x50]",
        "movups xmm1, xmmword ptr [rsp + 0x60]",
        "movups xmm2, xmmword ptr [rsp + 0x70]",
        "movups xmm3, xmmword ptr [rsp + 0x80]",
        "movups xmm4, xmmword ptr [rsp + 0x90]",
        "movups xmm5, xmmword ptr [rsp + 0xa0]",
        "add rsp, 0xb8",
        "test cl, cl",
        "jnz 2f",
        "mov rcx, qword ptr [rip + {pool}]",
        "mov rcx, qword ptr [rcx]",
        "ret",
        "2:",
        "add qword ptr [rsp], {given}",
        "ret",
        take_back = sym take_back,
        pool = sym POOL,
        given = const GIVEN,
    )
}

/// How far behind the two places the title goes on, from where they return to.
const TABLE: SpareJobs = leonida_game::hooks::SPARE_JOBS;
const TAKEN: usize = TABLE.taken - TABLE.empty.rva - TABLE.empty.entry.length();
const GIVEN: usize = TABLE.given - TABLE.give.rva - TABLE.give.entry.length();

/// What there is to say since the last time: the first, then each doubling. For the one thread that asks now and then.
pub fn notice() -> Option<String> {
    static TOLD: AtomicU64 = AtomicU64::new(0);
    let (told, n) = (TOLD.load(Ordering::Relaxed), LENT.load(Ordering::Relaxed));
    if n == told || n < 2 * told {
        return None;
    }
    TOLD.store(n, Ordering::Relaxed);
    Some(format!("spare jobs: the title's pool of jobs was empty; {n} of the layer's stood in so far (LEONIDA_SPARE_JOBS)"))
}

/// Puts both in place in the image at `base` if there is a table for its build and the switch has not turned it off.
/// Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_SPARE_JOBS") {
        tracing::info!("spare jobs: off (LEONIDA_SPARE_JOBS)");
        return;
    }
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.spare_jobs) else {
        return;
    };
    // SAFETY: mapped code of this image (the table is for its hash), read before anything is written.
    if [&table.taking, &table.giving].iter().any(|code| !unsafe { code.stands(base) }) {
        tracing::warn!("spare jobs: the title's code is not the one the table names; left as it is");
        return;
    }
    POOL.store(base + table.pool, Ordering::Relaxed);
    // (The way back first: without it no job of ours may go out.)
    for (at, hook) in [(&table.give, done as *const () as usize), (&table.empty, wanted as *const () as usize)] {
        // SAFETY: one whole instruction of this exact image each, entered at its start alone; what stands in for it does
        // what it did, or goes on where the title does with a job; no title code runs yet.
        if let Err(e) = unsafe { leonida_loader::call_stub(base + at.rva, &at.entry, &crate::hooks::jump_to(hook)) } {
            tracing::warn!("spare jobs: title+{:#x} left as it is: {e}", at.rva);
            return;
        }
    }
    tracing::info!("hook: an empty pool of jobs is no wait without end (LEONIDA_SPARE_JOBS)");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[repr(C)]
    struct Pool {
        jobs: usize,
        stride: u32,
    }

    /// Calls `code` as the title's two places do, with `rsi` and `r12` as given: `rbx` and `rcx` after it, and where it
    /// came back to: 0 behind the call, 1 so many bytes (`far`) further on.
    #[cfg(windows)]
    fn called(code: usize, far: usize, rsi: usize, r12: usize) -> (usize, usize, u32, u64) {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        // call rax; mov r8d, 0; ret, and at `far` behind the call: mov r8d, 1; ret
        let mut page = vec![0xFF, 0xD0, 0x41, 0xB8, 0, 0, 0, 0, 0xC3];
        page.resize(2 + far, 0xCC);
        page.extend([0x41, 0xB8, 1, 0, 0, 0, 0xC3]);
        let (rbx, rcx, way, kept): (usize, usize, u64, u64);
        // SAFETY: a page of the test's own (kept), run with an aligned stack that has room above it for the title's store.
        unsafe {
            let at = VirtualAlloc(std::ptr::null(), page.len(), MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as *mut u8;
            assert!(!at.is_null());
            std::ptr::copy_nonoverlapping(page.as_ptr(), at, page.len());
            std::arch::asm!(
                "push rbx",
                "push rsi",
                "push rbp",
                "mov rbp, rsp",
                "and rsp, -16",
                "sub rsp, 0x48", // (the page is called too: its own call has the stack on 16 bytes)
                "xor ebx, ebx",
                "mov rsi, r9",
                "mov r14, r10",
                "mov qword ptr [rsp + 0x20], 0",
                "call r11",
                "mov r9, rbx",
                "mov r10, qword ptr [rsp + 0x20]",
                "mov rsp, rbp",
                "pop rbp",
                "pop rsi",
                "pop rbx",
                inout("rax") code => _,
                inout("r9") rsi => rbx,
                inout("r10") 0x5678_u64 => kept,
                inout("r11") at => _,
                in("r12") r12,
                out("r14") _,
                out("rcx") rcx,
                out("r8") way,
                out("rdx") _,
                out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _, out("xmm4") _, out("xmm5") _,
            );
        }
        (rbx, rcx, way as u32, kept)
    }

    /// One test, as all have the same places.
    #[test]
    #[cfg(windows)]
    fn an_empty_pool_lends_ours_and_each_comes_back_once() {
        let pool = Pool { jobs: 0x1000, stride: SpareJobs::JOB as u32 };
        let pool_at = &raw const pool as usize;
        POOL.store(&raw const pool_at as usize, Ordering::Relaxed);
        let (plain, numbered) = ([0u64, 0], [0u64, u64::from(SpareJobs::NUMBERED)]);
        let want = |request: &[u64; 2]| called(wanted as *const () as usize, TAKEN, request.as_ptr() as usize, pool_at);
        let give = |job: usize| called(done as *const () as usize, GIVEN, job, pool_at);

        // A job of the pool's own goes back to it by the title's code, whose first load is done.
        assert_eq!((give(0x1130).1, give(0x1130).2), (pool_at, 0));
        // One that wants its number waits, and the title's store is done.
        let (rbx, _, way, kept) = want(&numbered);
        assert_eq!((rbx, way, kept), (0, 0, 0x5678));

        let (a, _, way, _) = want(&plain);
        assert!(way == 1 && a != 0 && a.is_multiple_of(64));
        let (b, _, _, _) = want(&plain);
        assert!(a.abs_diff(b) >= SpareJobs::JOB);
        assert_eq!(give(a).2, 1, "behind the title's own giving back");
        assert_eq!(want(&plain).0, a, "and is free again");
        assert!(notice().is_some_and(|said| said.contains("3 of the layer's")));

        // All of them, each once, and then the title's own wait.
        let mut all: Vec<usize> = (2..COUNT).map(|_| want_fast(pool_at)).chain([a, b]).collect();
        all.sort_unstable();
        assert!(all.windows(2).all(|w| w[1] - w[0] >= SpareJobs::JOB) && all[0] != 0);
        assert_eq!(want(&plain).2, 0);
        assert!(all.iter().all(|&job| take_back(job)));
        assert!(!take_back(all[COUNT - 1] + PLACE), "one past the last is not ours");

        let other = Pool { jobs: 0, stride: 0x1000 };
        // SAFETY: the test's own pool.
        assert_eq!(unsafe { lend((&raw const other).cast()) }, 0, "another build's longer job");
        let _ = pool.jobs + other.jobs;
    }

    fn want_fast(pool: usize) -> usize {
        // SAFETY: the test's own pool.
        unsafe { lend(pool as *const u8) }
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read: the code is the table's, and
    /// nothing branches into the two instructions that are replaced.
    #[test]
    fn the_two_places_are_entered_at_their_start_alone() {
        use iced_x86::{Decoder, DecoderOptions};
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        for (whole, at, on) in [(TABLE.taking, TABLE.empty, TABLE.taken), (TABLE.giving, TABLE.give, TABLE.given)] {
            let code = leonida_core::title_code::in_file(&file, whole.rva, whole.entry.length()).expect("in the file");
            assert!(whole.entry.is(code));
            assert_eq!(on, whole.rva + code.len());
            let first = &code[at.rva - whole.rva..][..at.entry.length()];
            assert!(at.entry.is(first));
            let decoder = Decoder::with_ip(64, code, whole.rva as u64, DecoderOptions::NONE);
            let inside = at.rva as u64 + 1..(at.rva + first.len()) as u64;
            assert!(decoder.into_iter().all(|i| !inside.contains(&i.near_branch64()) && !inside.contains(&i.ip())));
        }
    }
}
