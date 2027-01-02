//! What the PC did while a frame took long, for the frame's line in the log (`docs/PC_RENDER.md`, "Long frames").
//!
//! Most long frames of players' go to nothing of ours. Then these tell apart what else there is: the engine's own thread at work or waiting
//! ([`super::tick`]), many of its threads at work, another program that has the processors, memory that Windows had taken away and brings back,
//! a lot of reading.
use std::fmt;

use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessIoCounters, GetProcessTimes, GetSystemTimes, IO_COUNTERS};

/// Counts since the start: time of all processors together (in 100 ns), and what this program had.
#[derive(Clone, Copy, Default)]
struct Counts {
    ours: u64,
    idle: u64,
    all: u64,
    /// Pages Windows had to put in place for it, from the disk or not.
    pages: u32,
    /// Bytes it read from files.
    read: u64,
    /// New blocks of memory for reads of textures, their bytes, and the nanoseconds that took ([`super::files::new_blocks`]).
    blocks: [u64; 3],
}

impl Counts {
    /// (Some microseconds.)
    fn now() -> Option<Counts> {
        let time = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 7];
        let [born, gone, kernel, user, idle, all_kernel, all_user] = &mut t;
        // SAFETY: plain questions about this process and the system, with room for the answers; the memory's structure says how large it is.
        unsafe {
            let own = GetCurrentProcess();
            let mut memory: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            memory.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            let mut files: IO_COUNTERS = std::mem::zeroed();
            let known = GetProcessTimes(own, born, gone, kernel, user) != 0
                && GetSystemTimes(idle, all_kernel, all_user) != 0
                && K32GetProcessMemoryInfo(own, &mut memory, memory.cb) != 0
                && GetProcessIoCounters(own, &mut files) != 0;
            // (The kernel's time has the idle time in it.)
            known.then(|| Counts {
                ours: time(t[2]) + time(t[3]),
                idle: time(t[4]),
                all: time(t[5]) + time(t[6]),
                pages: memory.PageFaultCount,
                read: files.ReadTransferCount,
                blocks: super::files::new_blocks(),
            })
        }
    }
}

/// What there was between two frames.
#[derive(Debug, PartialEq)]
pub(super) struct Since {
    /// Processors this program kept at work, and all others together.
    ours: f64,
    others: f64,
    processors: usize,
    pages: u32,
    read: u64,
    blocks: [u64; 3],
}

impl fmt::Display for Since {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Since { ours, others, processors, pages, read, blocks: [blocks, bytes, took] } = self;
        write!(f, "this program had {ours:.1} of {processors} processors and others {others:.1}, {pages} pages were put in place for it, {} MiB read", read >> 20)?;
        // (Where that is none, as in most frames, nothing is said.)
        if *blocks == 0 {
            return Ok(());
        }
        write!(f, ", {blocks} new blocks of memory for textures' reads with {:.1} MiB in {:.1} ms", *bytes as f64 / f64::from(1 << 20), *took as f64 / 1e6)
    }
}

/// Asked once a frame.
#[derive(Default)]
pub(super) struct Meanwhile(Option<Counts>);

impl Meanwhile {
    /// A frame is over: what there was since the one before it.
    pub(super) fn frame(&mut self) -> Option<Since> {
        let now = Counts::now()?;
        let before = self.0.replace(now)?;
        between(&before, &now, std::thread::available_parallelism().map_or(1, usize::from))
    }
}

/// None if Windows counted nothing meanwhile (it does so every few milliseconds).
fn between(before: &Counts, now: &Counts, processors: usize) -> Option<Since> {
    let all = now.all.checked_sub(before.all).filter(|&all| all > 0)? as f64;
    let part = |n: u64| (n as f64 / all).min(1.0) * processors as f64;
    let ours = part(now.ours.saturating_sub(before.ours));
    let idle = part(now.idle.saturating_sub(before.idle));
    Some(Since {
        ours,
        others: (processors as f64 - idle - ours).max(0.0),
        processors,
        pages: now.pages.wrapping_sub(before.pages),
        read: now.read.saturating_sub(before.read),
        blocks: std::array::from_fn(|n| now.blocks[n].saturating_sub(before.blocks[n])),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_processors_time_is_ours_others_and_nobodys() {
        let before = Counts { ours: 1_000, idle: 50_000, all: 100_000, pages: u32::MAX - 1, read: 5 << 20, blocks: [7, 1 << 20, 5_000_000] };
        // Of sixteen processors four were ours, two others'.
        let now = Counts { ours: 1_000 + 4_000, idle: 50_000 + 10_000, all: 100_000 + 16_000, pages: 8, read: 12 << 20, blocks: [7, 1 << 20, 5_000_000] };
        let since = between(&before, &now, 16).unwrap();
        assert_eq!(since, Since { ours: 4.0, others: 2.0, processors: 16, pages: 10, read: 7 << 20, blocks: [0; 3] });
        assert_eq!(since.to_string(), "this program had 4.0 of 16 processors and others 2.0, 10 pages were put in place for it, 7 MiB read");
        let now = Counts { blocks: [10, (1 << 20) + (5 << 19), 6_300_000], ..now };
        assert!(between(&before, &now, 16).unwrap().to_string().ends_with(", 7 MiB read, 3 new blocks of memory for textures' reads with 2.5 MiB in 1.3 ms"));
        assert_eq!(between(&now, &now, 16), None, "nothing was counted");
    }

    /// How long this thread was at work until now, as Windows counts it for the program too: in seconds.
    fn worked() -> f64 {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};
        let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
        let [born, gone, kernel, user] = &mut t;
        // SAFETY: a plain question about this thread, with room for the answers.
        assert_ne!(unsafe { GetThreadTimes(GetCurrentThread(), born, gone, kernel, user) }, 0);
        [t[2], t[3]].map(|t| (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) as f64 / 1e7).iter().sum()
    }

    #[test]
    fn pages_somebody_touches_and_time_somebody_works_are_seen() {
        let mut m = Meanwhile::default();
        assert_eq!(m.frame(), None, "the first has none before it");
        let (began, before) = (std::time::Instant::now(), worked());
        let mut pages = vec![0u8; 64 << 20];
        // (Where other programs have the processors, a tenth of a second at work takes long: the program has to have had what this thread had, not a set share.)
        while worked() - before < 0.1 && began.elapsed() < std::time::Duration::from_secs(60) {
            pages.iter_mut().step_by(4096).for_each(|b| *b = b.wrapping_add(1));
        }
        let had = (worked() - before) / began.elapsed().as_secs_f64();
        let since = m.frame().unwrap();
        assert!(since.pages >= 1000 && since.ours > 0.0 && since.ours > 0.5 * had, "{since}, and this thread alone {had:.3}");
        assert!(since.ours + since.others <= since.processors as f64 + 0.01, "{since}");
        assert!(pages[4096] > 0);
    }
}
