//! How a game the player stops is ended: asked first, as the cross of its window asks it. leonida.exe then lets the title
//! suspend, finishes the save being written, and keeps the pipelines made since its start; a process ended from outside
//! does none of it. A game that has no window yet, or whose window answers nobody, is ended at once.

use std::time::Duration;

/// How long a game that was asked may take. leonida.exe gives the title's suspend a second, a save under way three and
/// its list of pipelines two; the rest is for writing the pipelines on a slow drive.
pub const CLOSES_WITHIN: Duration = Duration::from_secs(10);

/// The same for the native engine, whose game is a program below leonida.exe: a second for the title's suspend and eight for
/// the saves (`system/ending.rs`), or, while its pipelines are made, twelve for those in hand (`render/prepare.rs`).
pub const NATIVE_CLOSES_WITHIN: Duration = Duration::from_secs(14);

/// Whether a window of the game is the one to ask: one that is shown, and none of leonida.exe's own tool windows, which
/// have nothing to close.
#[cfg_attr(not(windows), allow(dead_code))]
fn is_the_games(shown: bool, extended_style: u32) -> bool {
    const TOOL_WINDOW: u32 = 0x80; // WS_EX_TOOLWINDOW
    shown && extended_style & TOOL_WINDOW == 0
}

/// Asks the game in `process` to close, or, where that one has no window, in the programs of its `family`. How long it may
/// take now; `None`: there is nothing to ask, and it has to be ended.
#[cfg(windows)]
pub fn ask(process: u32, family: Option<&Family>) -> Option<Duration> {
    if ask_windows(&[process]) {
        return Some(CLOSES_WITHIN);
    }
    ask_windows(&family?.processes()).then_some(NATIVE_CLOSES_WITHIN)
}

#[cfg(windows)]
fn ask_windows(processes: &[u32]) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongW, IsHungAppWindow, IsWindowVisible};
    let mut asked = false;
    for window in windows_of(processes) {
        // SAFETY: plain queries on a window handle; one that is gone by now gives no window's answers.
        let (shown, style, hung) = unsafe {
            (IsWindowVisible(window).as_bool(), GetWindowLongW(window, GWL_EXSTYLE) as u32, IsHungAppWindow(window).as_bool())
        };
        // (A window that takes no message would only make the player wait.)
        if is_the_games(shown, style) && !hung {
            asked |= post_close(window);
        }
    }
    asked
}

/// Under Proton the game's window is Wine's: a program in there asks it (`Runner::stop`, [`askers`]).
#[cfg(not(windows))]
pub fn ask(_process: u32, _family: Option<&Family>) -> Option<Duration> {
    None
}

/// [`CLOSES_WITHIN`] on Linux, with the time Proton takes to start what asks the game (about 2 s, more on a busy PC).
#[cfg(target_os = "linux")]
pub const LINUX_CLOSES_WITHIN: Duration = Duration::from_secs(16);

/// The same for the native engine, by [`NATIVE_CLOSES_WITHIN`].
#[cfg(target_os = "linux")]
pub const LINUX_NATIVE_CLOSES_WITHIN: Duration = Duration::from_secs(20);

/// The commands that ask the game of `config` to close, in the same Wine prefix: Wine's own `taskkill`, which sends its
/// windows what their cross sends, and says so by its exit code when there is none. (By the program's name: the number a
/// game has in Wine is not the one Linux gives it.) `native`: the native engine plays, whose game is a program of its own.
#[cfg(target_os = "linux")]
pub fn askers(config: &crate::config::Config, base: &std::path::Path, root: &std::path::Path, native: bool) -> Vec<std::process::Command> {
    // (leonida.exe has no window then; where the usual engine had to start instead, it has.)
    let names = config.paths.leonida_exe.file_name().map(ToOwned::to_owned).into_iter().chain(native.then(|| crate::native_engine::GAME.into()));
    let mut config = config.clone();
    config.launch.use_gamemode = false;
    // (`-im`: an argument that begins with a slash is taken for a path.)
    // One command for each: `taskkill` told two names says that it failed when it finds one of them alone.
    let ask = |name| {
        let asked = ["-im".into(), name];
        crate::linux::wrap_windows_command(&config, base, std::path::Path::new("taskkill"), root, &asked, &[], false).ok()
    };
    names.filter_map(ask).collect()
}

/// Runs `askers` aside, all at once; `nobody` becomes true when none reached a window of a game. (One still at work when the game's time is
/// up, on a PC with a lot to do, is no answer: the game has all of its time.)
#[cfg(target_os = "linux")]
pub fn ask_through(askers: Vec<std::process::Command>, nobody: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    std::thread::spawn(move || {
        let ask = |mut asker: std::process::Command| {
            std::thread::spawn(move || {
                match crate::process::output_within(&mut asker, LINUX_NATIVE_CLOSES_WITHIN) {
                    Ok(Some(said)) => said.status.success(),
                    // (Still at work: it says neither.)
                    Ok(None) => true,
                    Err(_) => false,
                }
            })
        };
        let asked: Vec<_> = askers.into_iter().map(ask).collect();
        let reached = asked.into_iter().filter_map(|one| one.join().ok()).filter(|reached| *reached).count() > 0;
        nobody.store(!reached, std::sync::atomic::Ordering::Release);
    });
}

/// leonida.exe and every program that came of it, however many parents are gone: the native engine's game is two programs
/// below, and one that begins anew starts the next and ends.
#[cfg(windows)]
pub struct Family(std::os::windows::io::OwnedHandle);

#[cfg(windows)]
impl Family {
    /// The family of a process that was only just started. `None`: Windows makes none, and the process stands for itself.
    pub fn of(process: &std::process::Child) -> Option<Self> {
        // It holds nobody back and ends nobody by itself: a game goes on without its launcher, as it always did.
        Self::with(process, windows::Win32::System::JobObjects::JOB_OBJECT_LIMIT_BREAKAWAY_OK)
    }

    /// The same for a program that ends with this one, however this one ends.
    pub fn bound(process: &std::process::Child) -> Option<Self> {
        Self::with(process, windows::Win32::System::JobObjects::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
    }

    fn with(process: &std::process::Child, limit: windows::Win32::System::JobObjects::JOB_OBJECT_LIMIT) -> Option<Self> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows::Win32::{
            Foundation::HANDLE,
            System::JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
        };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = limit;
        // SAFETY: a job without a name that this owns, its limits with their size, and the live process's own handle.
        unsafe {
            let job = CreateJobObjectW(None, windows::core::PCWSTR::null()).ok()?;
            let family = Self(OwnedHandle::from_raw_handle(job.0));
            let size = size_of_val(&limits) as u32;
            SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size).ok()?;
            AssignProcessToJobObject(job, HANDLE(process.as_raw_handle())).ok()?;
            Some(family)
        }
    }

    fn job(&self) -> windows::Win32::Foundation::HANDLE {
        windows::Win32::Foundation::HANDLE(std::os::windows::io::AsRawHandle::as_raw_handle(&self.0))
    }

    /// The numbers of those that live, as many as there is room for.
    pub(crate) fn processes(&self) -> Vec<u32> {
        use windows::Win32::System::JobObjects::{JobObjectBasicProcessIdList, QueryInformationJobObject};
        const MOST: usize = 256;
        // JOBOBJECT_BASIC_PROCESS_ID_LIST: two numbers of 32 bits, how many there are and how many follow, then those, each as
        // wide as a pointer.
        let mut list = [0usize; MOST + 1];
        // SAFETY: a list of whole words of the size said, for the class asked for.
        let told = unsafe {
            QueryInformationJobObject(Some(self.job()), JobObjectBasicProcessIdList, list.as_mut_ptr().cast(), size_of_val(&list) as u32, None)
        };
        let follow = if told.is_ok() { list[0] >> 32 } else { 0 };
        list[1..].iter().take(follow).map(|&id| id as u32).collect()
    }

    /// Ends all of them at once.
    pub fn end(&self) {
        // SAFETY: this job's own handle.
        let _ = unsafe { windows::Win32::System::JobObjects::TerminateJobObject(self.job(), 1) };
    }
}

/// Under Proton leonida.exe's programs are Wine's.
#[cfg(not(windows))]
pub struct Family;

#[cfg(not(windows))]
impl Family {
    pub fn of(_process: &std::process::Child) -> Option<Self> {
        None
    }

    pub fn bound(_process: &std::process::Child) -> Option<Self> {
        None
    }

    pub fn end(&self) {}
}

#[cfg(windows)]
fn post_close(window: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE},
    };
    // SAFETY: a message without pointers, which nobody waits for.
    unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok()
}

/// The top-level windows of these processes.
#[cfg(windows)]
fn windows_of(processes: &[u32]) -> Vec<windows::Win32::Foundation::HWND> {
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM},
            UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId},
        },
        core::BOOL,
    };
    struct Search<'a> {
        processes: &'a [u32],
        found: Vec<HWND>,
    }
    unsafe extern "system" fn look(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: `search` is the one below, which outlives the enumeration and is used by nobody else meanwhile.
        let search = unsafe { &mut *(search.0 as *mut Search) };
        let mut owner = 0;
        // SAFETY: a plain query with a place for its answer.
        unsafe { GetWindowThreadProcessId(window, Some(&mut owner)) };
        if search.processes.contains(&owner) {
            search.found.push(window);
        }
        true.into()
    }
    let mut search = Search { processes, found: Vec::new() };
    // SAFETY: `look` runs only during this call.
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut search as isize)) };
    search.found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_window_that_is_shown_and_no_tool_is_the_games() {
        assert!(is_the_games(true, 0));
        assert!(is_the_games(true, 0x0004_0000));
        assert!(!is_the_games(false, 0));
        assert!(!is_the_games(true, 0x80 | 0x0008_0000));
    }

    /// A window that is never shown, so that nothing appears on the screen of whoever runs the tests.
    #[cfg(windows)]
    #[test]
    fn a_window_is_found_by_its_process_and_told_to_close() {
        use windows::{
            Win32::UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, MSG, PM_REMOVE, PeekMessageW, WINDOW_EX_STYLE, WM_CLOSE, WS_POPUP,
            },
            core::w,
        };
        // SAFETY: a window of a system class, made, read and destroyed on this thread.
        unsafe {
            let window =
                CreateWindowExW(WINDOW_EX_STYLE(0), w!("Static"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, None, None).unwrap();
            assert!(windows_of(&[0, std::process::id()]).contains(&window));
            assert!(!windows_of(&[0]).contains(&window) && !windows_of(&[]).contains(&window));
            assert!(post_close(window));
            let mut message = MSG::default();
            assert!(PeekMessageW(&mut message, Some(window), WM_CLOSE, WM_CLOSE, PM_REMOVE).as_bool());
            DestroyWindow(window).unwrap();
        }
        assert_eq!(ask(std::process::id(), None), None, "it has no window that is shown");
    }

    /// The game of the native engine: a program that a program of leonida.exe's started, whose parent may be gone.
    #[cfg(windows)]
    #[test]
    fn a_family_has_what_came_of_the_process_and_ends_as_one() {
        use std::{os::windows::process::CommandExt, process::Stdio, time::Instant};
        /// No console on the screen of whoever runs the tests.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // (cmd waits, runs another cmd, and that one says that it runs, then a ping of half a minute. Killed before the second
        // one has the console, the first would take it along.)
        let folder = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new("cmd")
            .raw_arg(r#"/c "ping -n 2 127.0.0.1 & cmd /c "echo.>runs & ping -n 30 127.0.0.1"""#)
            .current_dir(folder.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let family = Family::of(&child).unwrap();
        let start = Instant::now();
        let others = || family.processes().iter().filter(|&&id| id != child.id()).count();
        while (!folder.path().join("runs").exists() || others() < 2) && start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let all = family.processes();
        assert!(all.contains(&child.id()) && all.len() >= 3, "{all:?}");
        // The one at the top alone: the others go on, and are still known.
        child.kill().unwrap();
        child.wait().unwrap();
        let left = family.processes();
        assert!(!left.contains(&child.id()) && left.len() >= 2, "{left:?}");
        family.end();
        while !family.processes().is_empty() {
            assert!(start.elapsed() < Duration::from_secs(40), "{:?}", family.processes());
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
