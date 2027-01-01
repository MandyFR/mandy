//! Which of the engine's pictures lie in the same memory, found sooner.
//!
//! When the picture's size or the upscaler's mode changes, the engine lays its render targets out anew and writes down for each which later ones share a
//! page of 64 KiB with it. For every two of them it holds each page of one against each page of the other. Here the pages of the first are marked in a
//! table of bits once, and those of the others looked up in it. What is asked, in which order, and what is written down stay the engine's.
//!
//! `LEONIDA_NATIVE_SHARED_PAGES=0`: as it was. (origin: NOTICE.md)

use std::sync::Mutex;

const SWITCH: &str = "LEONIDA_NATIVE_SHARED_PAGES";
/// The comparison with what leads to it and what follows, which hand over the counts and take the answer.
const AROUND: std::ops::Range<usize> = 0x247_4223..0x247_42B5;
const IS: &str = "1373676c01cbc6debea340f08290ed9cda7a9333af0e27d0090a0002aa3e1a96";
/// The comparison itself.
const START: usize = 0x247_423D;
const END: usize = 0x247_4288;

const PAGES: usize = 1 << 16;
/// So few pairs are compared as quickly as marked.
const FEW: usize = 64;

/// The pages of the picture all others are held against, and a bit for each.
struct Marks {
    pages: Vec<u64>,
    bits: [u64; PAGES / 64],
}

impl Marks {
    /// `false`: a page has no bit here, or there is no memory.
    fn mark(&mut self, pages: &[u64]) -> bool {
        // (By what is in the list: its memory may be another picture's by now.)
        if self.pages == pages {
            return true;
        }
        let more = pages.len().saturating_sub(self.pages.len());
        if pages.iter().any(|&p| p >= PAGES as u64) || self.pages.try_reserve(more).is_err() {
            return false;
        }
        self.bits.fill(0);
        self.pages.clear();
        self.pages.extend_from_slice(pages);
        for &p in pages {
            self.bits[p as usize / 64] |= 1 << (p % 64);
        }
        true
    }

    fn has(&self, page: u64) -> bool {
        usize::try_from(page / 64).ok().and_then(|at| self.bits.get(at)).is_some_and(|word| word & (1 << (page % 64)) != 0)
    }
}

/// Whether a page is in both.
fn share(a: &[u64], b: &[u64]) -> bool {
    static MARKS: Mutex<Marks> = Mutex::new(Marks { pages: Vec::new(), bits: [0; PAGES / 64] });
    if a.len().saturating_mul(b.len()) > FEW
        && let Ok(mut marks) = MARKS.lock()
        && marks.mark(a)
    {
        return b.iter().any(|&page| marks.has(page));
    }
    a.iter().any(|page| b.contains(page))
}

/// # Safety
/// Each list that is not empty has as many pages as is said.
unsafe extern "system" fn asked(a: *const u64, n: u32, b: *const u64, m: u32) -> u32 {
    if n == 0 || m == 0 {
        return 0;
    }
    // SAFETY: by contract.
    let (a, b) = unsafe { (std::slice::from_raw_parts(a, n as usize), std::slice::from_raw_parts(b, m as usize)) };
    share(a, b).into()
}

/// In the engine's comparison rax and r9 say which two pictures, r8d and r11d how many pages each has, and the lists are named at `[rbp+10h]`. What is
/// still needed behind it of the registers a call may change is kept; the answer is in ecx. (Five of them make the stack even again for a call.)
#[unsafe(naked)]
unsafe extern "system" fn in_its_place() {
    core::arch::naked_asm!(
        "push rax", "push rdx", "push r8", "push r9", "push r10",
        "mov rcx, [rbp + 0x10]",
        "mov edx, r8d",
        "mov r8, [rcx + r9*8]",
        "mov rcx, [rcx + rax*8]",
        "mov r9d, r11d",
        "sub rsp, 0x20",
        "call {asked}",
        "add rsp, 0x20",
        "mov ecx, eax",
        "pop r10", "pop r9", "pop r8", "pop rdx", "pop rax",
        "ret",
        asked = sym asked,
    )
}

/// `mov rcx, in_its_place; call rcx; mov r15d, ecx; jmp END`.
fn ours() -> [u8; END - START] {
    let mut code = [0xCC; END - START];
    code[..2].copy_from_slice(&[0x48, 0xB9]);
    code[2..10].copy_from_slice(&(in_its_place as *const () as usize).to_le_bytes());
    code[10..17].copy_from_slice(&[0xFF, 0xD1, 0x41, 0x89, 0xCF, 0xEB, (END - START - 17) as u8]);
    code
}

/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(super) unsafe fn install(base: usize) {
    if !super::enabled(SWITCH) {
        tracing::info!("the engine: which pictures share memory is found its own way ({SWITCH}=0)");
        return;
    }
    let mut code = [0; AROUND.end - AROUND.start];
    if !super::image::read(base + AROUND.start, &mut code) || blake3::hash(&code).to_hex().as_str() != IS {
        tracing::warn!("the engine: which pictures share memory is found its own way: the code at +{:#x} is another", AROUND.start);
        return;
    }
    let old = &code[START - AROUND.start..END - AROUND.start];
    // SAFETY: by contract; the loop is entered at its beginning alone and goes on at `END`.
    match unsafe { super::change(base, START, old, &ours(), "which pictures share memory") } {
        Ok(()) => tracing::info!("the engine: which pictures share memory is looked up in a table ({SWITCH}=0: as it was)"),
        Err(why) => tracing::warn!("{why}; it stays"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn the_games_program_has_the_comparison() {
        let Some(file) = super::super::mapped::program() else { return };
        let code = super::super::mapped::code(&file, AROUND.start, AROUND.len()).expect("the place");
        assert_eq!(blake3::hash(code).to_hex().as_str(), IS);
    }

    #[test]
    fn a_page_is_found_wherever_it_lies_and_lists_may_be_empty() {
        // SAFETY: nobody looks into lists of no pages.
        assert_eq!(unsafe { asked(std::ptr::null(), 0, std::ptr::null(), 0) }, 0);
        for page in [0, 63, 64, 65, 65535, 65536, u64::MAX] {
            let a = [page; 9];
            for n in [1, 8, 9] {
                assert!(share(&a, &a[..n]) && !share(&a, &[page ^ 64; 9][..n]), "{page}");
            }
        }
        // The same memory with other pages in it, and a page that has no bit.
        let mut a = [1; 9];
        assert!(share(&a, &[1; 9]));
        a.fill(2);
        assert!(!share(&a, &[1; 9]) && share(&a, &[2; 9]));
        a[0] = u64::MAX;
        assert!(share(&a, &[u64::MAX; 9]) && !share(&a, &[1; 9]));
    }

    #[test]
    fn it_says_what_every_page_held_against_every_other_says() {
        let mut seed = 7u64;
        let mut shared = 0;
        for round in 0..4000usize {
            let end = if round % 10 == 0 { PAGES + 400 } else { 3000 } as u64;
            let mut list = |n: usize| {
                let next = |_| {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    end - 1 - (seed >> 33) % 3000
                };
                (0..n).map(next).collect::<Vec<_>>()
            };
            let (a, b) = (list(round % 91), list(round % 38));
            let want = a.iter().any(|page| b.contains(page));
            shared += u32::from(want);
            assert_eq!((share(&a, &b), share(&b, &a)), (want, want));
        }
        assert!((400..3600).contains(&shared), "{shared}");
    }

    /// The engine's own loop over the later pictures for one of them, entered where it begins; it returns behind its end, where the test put a `ret`.
    #[unsafe(naked)]
    unsafe extern "system" fn scan(entry: usize, frame: *mut usize, which: usize) -> usize {
        core::arch::naked_asm!(
            "push rbx", "push rbp", "push rdi", "push rsi", "push r12", "push r13", "push r14", "push r15",
            "sub rsp, 0x20",
            "mov rbp, rdx",
            "mov r15, [rbp]",
            "mov r13, [rbp - 8]",
            "mov rax, r8",
            "xor edx, edx",
            "call rcx",
            "add rsp, 0x20",
            "pop r15", "pop r14", "pop r13", "pop r12", "pop rsi", "pop rdi", "pop rbp", "pop rbx",
            "ret",
        )
    }

    #[repr(C)]
    struct Target {
        which: *const usize,
        bytes: u32,
        _more: u32,
        _address: u64,
    }

    /// What the loop at `base` writes down for each picture, and how long it took.
    fn written(base: usize, pages: &[Vec<u64>]) -> (Vec<Vec<usize>>, Duration) {
        let ids: Vec<usize> = (0..pages.len()).collect();
        let targets: Vec<_> = pages.iter().zip(&ids).map(|(list, which)| Target { which, bytes: (list.len() as u32) << 16, _more: 0, _address: 0 }).collect();
        let lists: Vec<_> = pages.iter().map(|p| p.as_ptr()).collect();
        let mut found = vec![0usize; pages.len()];
        let mut frame = [pages.len(), targets.as_ptr() as usize, 0, lists.as_ptr() as usize, found.as_mut_ptr() as usize];
        let since = Instant::now();
        let of = |which| {
            // SAFETY: the loop has the table, the lists and the room it expects, on a stack that is even.
            let n = unsafe { scan(base + 0x247_41F2, &raw mut frame[1], which) };
            found[..n].to_vec()
        };
        ((0..pages.len()).map(of).collect(), since.elapsed())
    }

    #[test]
    #[ignore = "needs the game's program (LEONIDA_NATIVE_TEST_PROGRAM)"]
    fn the_engines_loop_writes_down_the_same() {
        let base = super::super::mapped::mapped();
        // SAFETY: a copy nobody else runs; behind the loop it returns how many it found (`mov eax, edx; ret`).
        unsafe { leonida_native_loader::patch(base + AROUND.end, &[0x48, 0x8B, 0x45, 0x08], &[0x89, 0xD0, 0xC3, 0xCC]) }.unwrap();
        let small = vec![vec![0, 1, 2], vec![], vec![2, 8], vec![7], vec![8, 0]];
        // 640 pictures with 65,000 pages, which go round a pool twice.
        let mut next = 0u64;
        let mut list = |n: u64| (0..n).map(|_| (next % 32_768, next += 1).0).collect::<Vec<_>>();
        let large: Vec<_> = (0..640).map(|i| list(if i < 40 { 1000 } else if i < 440 { 42 } else { 41 })).collect();
        assert_eq!(written(base, &small).0, [vec![2, 4], vec![], vec![4], vec![], vec![]]);
        let (by_the_engine, before) = written(base, &large);
        // SAFETY: the loop is through.
        unsafe { install(base) };
        assert!(super::super::image::matches(base, START, &ours()));
        assert_eq!(written(base, &small).0, [vec![2, 4], vec![], vec![4], vec![], vec![]]);
        let (by_us, after) = written(base, &large);
        assert!(by_us == by_the_engine && by_us.iter().map(Vec::len).sum::<usize>() > 500);
        println!("640 pictures, 65,000 pages: {before:?} the engine's way, {after:?} ours");
    }
}
