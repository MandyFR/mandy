//! For tests: the program of this build in memory as it is mapped when the game runs. From an earlier port (origin: NOTICE.md).

/// A copy of the executable `LEONIDA_NATIVE_TEST_PROGRAM` names (read only),
/// laid out as it is mapped, relocated for where it lies, writable and
/// executable. No import is bound: only code that calls none can run in it.
pub fn mapped() -> usize {
    laid_out(&std::fs::read(std::env::var_os("LEONIDA_NATIVE_TEST_PROGRAM").expect("LEONIDA_NATIVE_TEST_PROGRAM")).expect("the executable"))
}

/// The same of the executable `file`.
pub fn laid_out(file: &[u8]) -> usize {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
    let u16_at = |b: &[u8], at: usize| u16::from_le_bytes([b[at], b[at + 1]]) as usize;
    let u32_at = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
    let u64_at = |b: &[u8], at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
    let optional = u32_at(file, 0x3C) + 24;
    let size = u32_at(file, optional + 56);
    // SAFETY: a new block, kept for the test process's life.
    let base = unsafe { VirtualAlloc(std::ptr::null(), size, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) } as usize;
    assert_ne!(base, 0);
    // SAFETY: the block above.
    let image = unsafe { std::slice::from_raw_parts_mut(base as *mut u8, size) };
    let headers = u32_at(file, optional + 60);
    image[..headers].copy_from_slice(&file[..headers]);
    for i in 0..u16_at(file, optional - 18) {
        let s = optional + u16_at(file, optional - 4) + 40 * i;
        let (to, len, from) = (u32_at(file, s + 12), u32_at(file, s + 16), u32_at(file, s + 20));
        let len = len.min(size - to);
        image[to..to + len].copy_from_slice(&file[from..from + len]);
    }
    let by = (base as u64).wrapping_sub(u64_at(file, optional + 24));
    let (mut at, len) = (u32_at(file, optional + 152), u32_at(file, optional + 156));
    let end = at + len;
    while at + 8 <= end {
        let (page, block) = (u32_at(image, at), u32_at(image, at + 4));
        for e in (at + 8..at + block).step_by(2) {
            let entry = u16_at(image, e);
            if entry >> 12 == 10 {
                let slot = page + (entry & 0xFFF);
                let value = u64_at(image, slot).wrapping_add(by);
                image[slot..slot + 8].copy_from_slice(&value.to_le_bytes());
            }
        }
        at += block.max(8);
    }
    base
}

/// The game's program as a file, from `LEONIDA_GAME_DIR` or `LEONIDA_NATIVE_TEST_PROGRAM`. `None`, and said: there is none on this PC.
pub fn program() -> Option<Vec<u8>> {
    let of_folder = std::env::var_os("LEONIDA_GAME_DIR").map(|dir| std::path::Path::new(&dir).join(crate::title::PROGRAM));
    let file = of_folder.or_else(|| std::env::var_os("LEONIDA_NATIVE_TEST_PROGRAM").map(Into::into)).and_then(|path| std::fs::read(path).ok());
    if file.is_none() {
        println!("SKIP: no program of the game's (LEONIDA_GAME_DIR)");
    }
    file
}

/// Whether the calling test has a process to itself, as one needs that changes what the whole process has (a change can be put into the program once).
/// If it has not, it is run in one here, and has to pass there.
pub fn alone() -> bool {
    use std::os::windows::process::CommandExt;
    const ALONE: &str = "LEONIDA_NATIVE_TEST_ALONE";
    const NO_WINDOW: u32 = 0x0800_0000;
    if std::env::var_os(ALONE).is_some() {
        return true;
    }
    let name = std::thread::current().name().expect("a test's name").to_owned();
    let mut run = std::process::Command::new(std::env::current_exe().expect("this program"));
    let ran = run.args(["--exact", &name, "--include-ignored", "--nocapture"]).env(ALONE, "1").creation_flags(NO_WINDOW).output().expect("this program once more");
    let said = String::from_utf8_lossy(&ran.stdout);
    println!("{said}");
    assert!(ran.status.success() && said.contains("1 passed"), "{}", String::from_utf8_lossy(&ran.stderr));
    false
}

/// `len` bytes of it that are at `rva` when it is mapped.
pub fn code(file: &[u8], rva: usize, len: usize) -> Option<&[u8]> {
    let u16_at = |at: usize| u16::from_le_bytes([file[at], file[at + 1]]) as usize;
    let u32_at = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    let optional = u32_at(0x3C) + 24;
    (0..u16_at(optional - 18)).map(|i| optional + u16_at(optional - 4) + 40 * i).find_map(|s| {
        let (to, bytes, from) = (u32_at(s + 12), u32_at(s + 16), u32_at(s + 20));
        (to <= rva && rva + len <= to + bytes).then(|| &file[from + rva - to..][..len])
    })
}
