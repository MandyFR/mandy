//! How much of the PC's memory this program has.
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::GetCurrentProcess;

/// What is this program's alone, in the PC's memory or put away. On a Mac what is in the Mac's memory, without what macOS packed away: Wine there says nothing of the former, and
/// for the page file it counts all addresses that were ever asked for (112 GiB in play on a Mac with 36).
///
/// (For F1's figure. What looks on while pipelines are compiled, `render/filling.rs`, asks Windows itself and hears nought there: what compiling takes of a Mac's memory was not
/// measured yet.)
pub(crate) fn memory() -> Option<u64> {
    let mut of = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
    // SAFETY: a question about this process, with a structure that says how large it is.
    let known = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut of).cast::<PROCESS_MEMORY_COUNTERS>(), of.cb) }.as_bool();
    known.then(|| if crate::panels::on_mac() { of.WorkingSetSize as u64 } else { of.PrivateUsage as u64 })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All of the PC's memory, in bytes.
    fn all() -> u64 {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut all = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        // SAFETY: a question with a structure that says how large it is.
        unsafe { GlobalMemoryStatusEx(&mut all) };
        all.ullTotalPhys
    }

    #[test]
    fn it_is_no_more_than_the_pc_has_and_grows_with_what_is_used() {
        let before = memory().expect("a figure");
        assert!(before > 1 << 20 && before < all(), "{before}");
        let more = std::hint::black_box(vec![1u8; 256 << 20]);
        let now = memory().expect("a figure");
        assert!(now >= before + (128 << 20), "{before} {now}");
        drop(more);
    }
}
