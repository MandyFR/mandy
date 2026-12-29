//! `LEONIDA_DRIVER_THREADS_ASIDE`: the driver's background compiles kept off the processors a frame is made on.
//!
//! For minutes after pipelines were made or read, the driver compiles their shaders a second time, better fitted to how
//! they are used, on the Direct3D 12 runtime's own idle-priority threads (`D3D Background Thread N`). What it makes goes
//! to Windows' shader cache, which is kept by the program's path: after an update, or in a new folder, all of it is made
//! again. On an RTX 4070 Laptop four such threads kept a core busy each over the first run of a new path. They run only
//! where a processor has nothing else to do, but that is then the other half of a core a title's thread runs on, and on
//! a laptop the power they take is the card's too. The runtime can be told to leave that work, in Windows' Developer
//! Mode alone (`crate::arc`, `LEONIDA_D3D12_BACKGROUND`).
//!
//! With the switch (on by itself on Intel's cards, and beside four slower processors or more) the work goes on, on fewer processors: the efficiency cores of a hybrid processor ([`go_to`]), the
//! last eighth of the logical processors of one with a single kind of core ([`last`]), and in Windows' efficiency mode.
//! It ends later, so the card draws longer with what the first compile made: a turn (`LEONIDA_TURNS`) says what the
//! threads cost the processor, not that.
//!
//! With or without it a line a minute says what those threads took, while they take something: a run in which they did
//! nothing says nothing of the switch.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md): where the threads are found, the last eighth and the
//! efficiency mode are theirs; the efficiency cores, the turns, the way back and the line, ours.

use std::collections::HashSet;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE, STILL_ACTIVE};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetExitCodeThread, GetProcessAffinityMask, GetThreadId, GetThreadTimes, OpenThread,
    SetThreadAffinityMask, SetThreadInformation, THREAD_POWER_THROTTLING_CURRENT_VERSION,
    THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE, THREAD_QUERY_LIMITED_INFORMATION,
    THREAD_SET_INFORMATION, ThreadPowerThrottling,
};

use crate::turns::{Said, Switch};

static ASIDE: Switch = Switch::on_where("LEONIDA_DRIVER_THREADS_ASIDE", &USUAL);

/// Where it is on by itself. The card is one of Intel's: their driver was seen to keep four processors of a player's sixteen busy, minute after minute,
/// while a quarter of the game's sound came too late. Or the processor has [`ENOUGH`] slower ones to do that work: with NVIDIA's threads kept there, on a
/// Core Ultra, 7 frames of three laps took more than 50 ms, against 22 and 47 (measured in the native engine).
static USUAL: AtomicBool = AtomicBool::new(false);
/// So many slower processors get through that work.
const ENOUGH: u32 = 4;

/// `STATUS_NO_MORE_ENTRIES`: there is no thread behind the last one.
const STATUS_NO_MORE_ENTRIES: i32 = 0x8000_001Au32 as i32;
/// What the runtime names its background threads, a number behind it.
const NAME: &str = "D3D Background Thread";
/// They are left one logical processor of so many, two at least (one core of eight).
const SHARE: u32 = 8;
/// The fewest logical processors for that: of fewer, the last ones are too large a part of the title's.
const LEAST: u32 = 12;
/// Between two looks for new threads, which the runtime makes as it has work: for the first [`EARLY`], and from then on.
const LOOKS: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(30)];
const EARLY: Duration = Duration::from_secs(120);
/// How soon a turn's change is followed.
const TURN: Duration = Duration::from_millis(50);
const MINUTE: Duration = Duration::from_secs(60);
/// What the threads take in a minute that is worth a line.
const WORTH_A_LINE: Duration = Duration::from_secs(1);

/// The processors for them on a processor with cores of more than one kind.
static SLOWER: OnceLock<usize> = OnceLock::new();

/// The thread placement (`leonida_hle` `placement`) knows slower cores for the driver's background compiles: `mask`.
/// Called before the device is made.
pub fn go_to(mask: usize) {
    let _ = SLOWER.set(mask);
}

fn enough(slower: Option<&usize>) -> bool {
    slower.is_some_and(|mask| mask.count_ones() >= ENOUGH)
}

/// The last of the processors `allowed` ([`SHARE`]), of a processor with one kind of core. `None`: the threads stay where
/// they are.
fn last(allowed: usize) -> Option<usize> {
    let of = allowed.count_ones();
    if of < LEAST {
        return None;
    }
    let mut left = allowed;
    while left.count_ones() > (of / SHARE).next_multiple_of(2).max(2) {
        left &= left - 1;
    }
    Some(left)
}

/// Where the threads go of the processors `allowed`, with the slower cores said to be `slower`.
fn aside_of(allowed: usize, slower: Option<usize>) -> Option<usize> {
    slower.map(|mask| mask & allowed).filter(|&mask| mask != 0).or_else(|| last(allowed))
}

/// One of the runtime's background threads.
struct Compiler {
    id: u32,
    /// (Kept open: its number is no other thread's meanwhile.)
    handle: HANDLE,
    aside: bool,
    /// Its processor time at the last line.
    told: Duration,
}

impl Compiler {
    fn open(id: u32) -> Option<Self> {
        // SAFETY: a plain call; a thread of this process, or null where it ended.
        let handle = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION | THREAD_SET_INFORMATION, 0, id) };
        (!handle.is_null()).then(|| Self { id, handle, aside: false, told: Duration::ZERO })
    }

    fn runs(&self) -> bool {
        let mut code = 0;
        // SAFETY: a live handle and a local.
        unsafe { GetExitCodeThread(self.handle, &mut code) != 0 && code == STILL_ACTIVE as u32 }
    }

    /// The processor time it took since it began.
    fn took(&self) -> Duration {
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut made, mut ended, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: a live handle and four locals.
        if unsafe { GetThreadTimes(self.handle, &mut made, &mut ended, &mut kernel, &mut user) } == 0 {
            return self.told;
        }
        let units = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        Duration::from_nanos((units(kernel) + units(user)) * 100)
    }

    /// Gives it the processors `mask`, in the efficiency mode or (`efficient` false) as Windows sees fit. Whether Windows
    /// did both.
    fn settle(&self, mask: usize, efficient: bool) -> bool {
        let speed = if efficient { THREAD_POWER_THROTTLING_EXECUTION_SPEED } else { 0 };
        let state = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: speed,
            StateMask: speed,
        };
        // SAFETY: a live handle, and `state` outlives the call.
        unsafe {
            let moved = SetThreadAffinityMask(self.handle, mask) != 0;
            let told = SetThreadInformation(self.handle, ThreadPowerThrottling, (&raw const state).cast(), size_of_val(&state) as u32);
            moved && told != 0
        }
    }
}

impl Drop for Compiler {
    fn drop(&mut self) {
        // SAFETY: opened by `open`, closed once.
        unsafe { CloseHandle(self.handle) };
    }
}

/// `NtGetNextThread` (windows-sys does not have it): opens the thread of a process that comes behind `before`, the first for none.
type NextThread =
    unsafe extern "system" fn(process: HANDLE, before: HANDLE, access: u32, attributes: u32, flags: u32, next: *mut HANDLE) -> i32;

fn next_thread() -> Option<NextThread> {
    static IT: OnceLock<Option<NextThread>> = OnceLock::new();
    *IT.get_or_init(|| {
        // SAFETY: a module that is always there; the function has the signature above.
        unsafe {
            let it = GetProcAddress(GetModuleHandleW(windows_sys::w!("ntdll.dll")), c"NtGetNextThread".as_ptr().cast())?;
            Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, NextThread>(it))
        }
    })
}

/// The numbers of this process's threads.
///
/// Asked for one by one: Windows' snapshot has the threads of every program, thousands, and is taken while others wait
/// for the same locks of the system's.
fn threads() -> Vec<u32> {
    one_by_one().unwrap_or_else(in_snapshot)
}

fn one_by_one() -> Option<Vec<u32>> {
    let next_thread = next_thread()?;
    let (mut ids, mut last) = (Vec::new(), std::ptr::null_mut());
    // SAFETY: plain queries; each handle is ours and is closed once, behind the call that goes on from it.
    unsafe {
        loop {
            let mut next = std::ptr::null_mut();
            let status = next_thread(GetCurrentProcess(), last, THREAD_QUERY_LIMITED_INFORMATION, 0, 0, &mut next);
            if !last.is_null() {
                CloseHandle(last);
            }
            match status {
                0 => ids.push(GetThreadId(next)),
                STATUS_NO_MORE_ENTRIES => break,
                _ => return None,
            }
            last = next;
        }
    }
    ids.retain(|&id| id != 0);
    Some(ids)
}

/// The same where the system has no such call, or it fails.
fn in_snapshot() -> Vec<u32> {
    let mut found = Vec::new();
    // SAFETY: a snapshot opened and closed here, the entry's size given as asked.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let ours = GetCurrentProcessId();
        let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
        let mut more = Thread32First(snapshot, &mut entry);
        while more != 0 {
            if entry.th32OwnerProcessID == ours {
                found.push(entry.th32ThreadID);
            }
            more = Thread32Next(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    found
}

/// The runtime's background threads known so far.
#[derive(Default)]
struct Compilers {
    known: Vec<Compiler>,
    /// Threads that are none of them.
    others: HashSet<u32>,
    /// Whether the last line said that they took something.
    busy: bool,
}

impl Compilers {
    /// Finds those made since the last look, by their name; lets those that ended go.
    fn look(&mut self) {
        self.known.retain(Compiler::runs);
        let now = threads();
        self.others.retain(|id| now.contains(id));
        for id in now {
            if self.others.contains(&id) || self.known.iter().any(|c| c.id == id) {
                continue;
            }
            let name = crate::stall::name_of(id);
            if name.starts_with(NAME) {
                self.known.extend(Compiler::open(id));
            } else if !name.is_empty() {
                // (One without a name is asked again: the runtime names a thread after making it.)
                self.others.insert(id);
            }
        }
    }

    /// Has them on the processors `to`, or (`aside` false) on all of the process's, `allowed`. How many Windows refused.
    fn place(&mut self, aside: bool, to: usize, allowed: usize) -> usize {
        let mut refused = 0;
        for c in self.known.iter_mut().filter(|c| c.aside != aside) {
            c.aside = aside;
            refused += usize::from(!c.settle(if aside { to } else { allowed }, aside));
        }
        refused
    }

    /// What they took since the last line.
    fn took(&mut self) -> Duration {
        self.known
            .iter_mut()
            .map(|c| {
                let now = c.took();
                now.saturating_sub(std::mem::replace(&mut c.told, now))
            })
            .sum()
    }

    /// The minute's line, where it has something to say: they took `took`, or they were busy and are at rest now.
    fn line(&mut self, took: Duration, how: &str) -> Option<String> {
        let busy = took >= WORTH_A_LINE;
        let was = std::mem::replace(&mut self.busy, busy);
        (busy || was).then(|| {
            format!(
                "driver's background compiles in the last minute: {} threads took {:.1} s of processor time ({:.2} \
                 processors), {how}",
                self.known.len(),
                took.as_secs_f64(),
                took.as_secs_f64() / MINUTE.as_secs_f64()
            )
        })
    }
}

/// The processors of `mask`, for the log.
fn listed(mask: usize) -> String {
    let on = |n: u32| n < usize::BITS && mask >> n & 1 != 0;
    let mut runs = Vec::new();
    let mut n = 0;
    while n < usize::BITS {
        if on(n) {
            let from = n;
            while on(n + 1) {
                n += 1;
            }
            runs.push(if from == n { from.to_string() } else { format!("{from}-{n}") });
        }
        n += 1;
    }
    runs.join(",")
}

/// Starts the thread that watches them, once the device is made, on a card of Intel's or not. Under Wine there are none.
pub(crate) fn start(intel: bool) {
    USUAL.store(intel || enough(SLOWER.get()), Ordering::Relaxed);
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let (mut allowed, mut system) = (0usize, 0usize);
        // SAFETY: a plain query on this process.
        if crate::host::on_wine() || unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut allowed, &mut system) } == 0 {
            return;
        }
        let to = aside_of(allowed, SLOWER.get().copied());
        match to {
            _ if !ASIDE.ever_on() => {}
            Some(to) => tracing::info!(
                "driver's background compiles: kept to processors {} of {} (LEONIDA_DRIVER_THREADS_ASIDE)",
                listed(to),
                allowed.count_ones()
            ),
            None => tracing::info!(
                "driver's background compiles: left on every processor, too few to set some aside ({} of {LEAST}) \
                 (LEONIDA_DRIVER_THREADS_ASIDE)",
                allowed.count_ones()
            ),
        }
        if let Err(error) = std::thread::Builder::new().name("leonida-driver-threads".into()).spawn(move || run(to, allowed)) {
            tracing::warn!(%error, "driver's background compiles: left as they are, no thread to watch them");
        }
    });
}

fn run(to: Option<usize>, allowed: usize) {
    let by_turns = ASIDE.said() == Said::ByTurns;
    let mut compilers = Compilers::default();
    let begun = Instant::now();
    let (mut look, mut line) = (begun, begun + MINUTE);
    let mut work = crate::driverwork::Work::begun();
    loop {
        let now = Instant::now();
        work.look(now);
        if now >= look {
            compilers.look();
            look = now + LOOKS[usize::from(now - begun >= EARLY)];
        }
        if let Some(to) = to {
            let refused = compilers.place(ASIDE.on(), to, allowed);
            if refused != 0 {
                tracing::debug!("driver's background compiles: Windows refused to place {refused} threads; they stay where they were");
            }
        }
        if now >= line {
            line = now + MINUTE;
            let how = match to {
                Some(to) if by_turns => format!("on every processor and on {} by turns", listed(to)),
                Some(to) if ASIDE.on() => format!("on processors {}", listed(to)),
                _ => "on every processor".to_owned(),
            };
            let took = compilers.took();
            if let Some(line) = compilers.line(took, &how) {
                tracing::info!("{line} (LEONIDA_DRIVER_THREADS_ASIDE)");
            }
        }
        std::thread::sleep(if by_turns { TURN } else { look.min(line).saturating_duration_since(now).min(crate::driverwork::EVERY) });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, Sender, channel};

    use windows_sys::Win32::System::Threading::{GetCurrentThreadId, GetThreadInformation, THREAD_QUERY_INFORMATION};

    use super::*;

    #[test]
    fn it_is_on_by_itself_beside_four_slower_processors() {
        assert_eq!([None, Some(&0b111), Some(&0b1111), Some(&0xff_0000)].map(enough), [false, false, true, true]);
    }

    /// Asked for one by one they are the same as in Windows' snapshot: this one and one that waits are in both.
    #[test]
    fn the_threads_one_by_one_are_those_of_the_snapshot() {
        let waits = Named::new("one of ours", Duration::ZERO);
        // SAFETY: a plain call.
        let me = unsafe { GetCurrentThreadId() };
        for found in [one_by_one().expect("the system's call"), in_snapshot(), threads()] {
            assert!(found.contains(&me) && found.contains(&waits.2), "{found:?}");
            assert_eq!(found.iter().collect::<HashSet<_>>().len(), found.len(), "each once");
        }
    }

    #[test]
    fn the_last_processors_are_left_to_them_and_a_small_machine_keeps_all() {
        assert_eq!(last(0xFFFF), Some(0xC000));
        assert_eq!(last(0xFFF), Some(0xC00));
        assert_eq!(last(0xFF_FFFF), Some(0xF0_0000));
        assert_eq!(last(0xFFFF_FFFF), Some(0xF000_0000));
        assert_eq!(last(0xFF), None);
        assert_eq!(last(0), None);
        assert_eq!(last(usize::MAX), Some(0xFF << (usize::BITS - 8)));
    }

    #[test]
    fn a_hybrid_processors_slower_cores_go_before_the_last_ones() {
        // (A Core Ultra's efficiency cores are not its last processors.)
        assert_eq!(aside_of(0x3F_FFFF, Some(0x3FC)), Some(0x3FC));
        assert_eq!(aside_of(0x3F, Some(0x3FC)), Some(0x3C), "within the process's");
        assert_eq!(aside_of(0xFFFF, Some(0xF_0000)), Some(0xC000), "none of the process's");
        assert_eq!(aside_of(0xFFFF, None), Some(0xC000));
        assert_eq!(aside_of(0xFF, None), None);
    }

    /// A thread of the name `name` that works for `work` and then waits to be let go.
    struct Named(Sender<()>, Option<std::thread::JoinHandle<()>>, u32);

    impl Named {
        fn new(name: &str, work: Duration) -> Self {
            let ((say, hear), (end, ended)): ((Sender<u32>, Receiver<u32>), _) = (channel(), channel::<()>());
            let thread = std::thread::Builder::new()
                .name(name.into())
                .spawn(move || {
                    let begun = Instant::now();
                    while begun.elapsed() < work {
                        std::hint::spin_loop();
                    }
                    // SAFETY: a plain query of the calling thread.
                    say.send(unsafe { GetCurrentThreadId() }).unwrap();
                    let _ = ended.recv();
                })
                .unwrap();
            Self(end, Some(thread), hear.recv().unwrap())
        }

        fn end(mut self) {
            self.0.send(()).unwrap();
            self.1.take().unwrap().join().unwrap();
        }
    }

    /// Whether Windows was told anything of the thread's speed, and what.
    fn efficient(c: &Compiler) -> (u32, u32) {
        let mut state = THREAD_POWER_THROTTLING_STATE { Version: THREAD_POWER_THROTTLING_CURRENT_VERSION, ControlMask: 0, StateMask: 0 };
        // SAFETY: a handle opened and closed here (asking takes more rights than telling), and a local of the size given.
        unsafe {
            let handle = OpenThread(THREAD_QUERY_INFORMATION, 0, c.id);
            let ok = GetThreadInformation(handle, ThreadPowerThrottling, (&raw mut state).cast(), size_of_val(&state) as u32);
            assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
            CloseHandle(handle);
        }
        (state.ControlMask, state.StateMask)
    }

    /// The mask the thread has, which it keeps.
    fn mask(c: &Compiler, now: usize) -> usize {
        // SAFETY: a live handle; the mask of before is what the call answers.
        unsafe { SetThreadAffinityMask(c.handle, now) }
    }

    fn allowed() -> usize {
        let (mut allowed, mut system) = (0usize, 0usize);
        // SAFETY: a plain query on this process.
        assert_ne!(unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut allowed, &mut system) }, 0);
        allowed
    }

    #[test]
    fn a_background_thread_of_the_runtime_is_moved_and_put_back_and_no_other() {
        let (theirs, other) = (Named::new(&format!("{NAME} 7"), Duration::ZERO), Named::new("leonida-of-the-tests", Duration::ZERO));
        let mut compilers = Compilers::default();
        compilers.look();
        assert!(compilers.others.contains(&other.2) && !compilers.others.contains(&theirs.2));
        // (A device another test made has some of its own.)
        compilers.known.retain(|c| c.id == theirs.2);
        assert_eq!(compilers.known.len(), 1);
        let all = allowed();
        let one = all & all.wrapping_neg();

        assert_eq!(compilers.place(false, one, all), 0);
        assert_eq!(mask(&compilers.known[0], all), all, "off: where it was");
        assert_eq!(compilers.place(true, one, all), 0);
        assert_eq!(mask(&compilers.known[0], one), one);
        let speed = THREAD_POWER_THROTTLING_EXECUTION_SPEED;
        assert_eq!(efficient(&compilers.known[0]), (speed, speed));
        assert_eq!(compilers.place(false, one, all), 0);
        assert_eq!(mask(&compilers.known[0], all), all);
        assert_eq!(efficient(&compilers.known[0]).0, 0, "Windows sees fit again");

        // A second look finds it once, and once it ended no more.
        compilers.look();
        assert_eq!(compilers.known.iter().filter(|c| c.id == theirs.2).count(), 1);
        let id = theirs.2;
        theirs.end();
        other.end();
        compilers.look();
        assert!(compilers.known.iter().all(|c| c.id != id));
    }

    #[test]
    fn what_a_thread_took_is_counted_once() {
        let busy = Named::new(&format!("{NAME} 8"), Duration::from_millis(300));
        let mut compilers = Compilers::default();
        compilers.look();
        compilers.known.retain(|c| c.id == busy.2);
        // (A machine that has less than a processor for it gives it less.)
        assert!(compilers.took() > Duration::ZERO);
        assert!(compilers.took() < Duration::from_millis(50));
        busy.end();
    }

    #[test]
    fn a_line_only_while_they_work_and_one_when_they_rest() {
        let mut compilers = Compilers::default();
        assert_eq!(compilers.line(Duration::from_millis(300), "on every processor"), None);
        let said = compilers.line(Duration::from_secs(90), "on processors 2-9").unwrap();
        assert!(said.contains("took 90.0 s") && said.contains("1.50 processors") && said.ends_with("on processors 2-9"), "{said}");
        assert!(compilers.line(Duration::ZERO, "").is_some(), "at rest: said once");
        assert_eq!(compilers.line(Duration::ZERO, ""), None);
    }

    #[test]
    fn processors_are_listed_by_runs() {
        assert_eq!(listed(0x3FC), "2-9");
        assert_eq!(listed(0b1011), "0-1,3");
        assert_eq!(listed(1 << (usize::BITS - 1)), (usize::BITS - 1).to_string());
        assert_eq!(listed(usize::MAX), format!("0-{}", usize::BITS - 1));
    }
}
