//! What the game did last, in a file that is whole however it ends.
//!
//! A game that is ended leaves nothing in the crash log: its window closed, the title ending itself, somebody ending it
//! from outside. Its own log says so, and is gone with the next start. This file is memory shared with the system: what
//! is stored in it is kept whatever becomes of the process, at the price of a copy, and those of the runs before stay
//! beside it. The first line says where the last update of the title was, the others what happened, the oldest written
//! over. One with no "the end" in it was ended from outside, or by the system.
//!
//! No name, no address and no code goes in here: players hand it over.

use std::fmt::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::System::Memory::{CreateFileMappingW, FILE_MAP_WRITE, MapViewOfFile, PAGE_READWRITE};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;

/// A line, its end included.
const LINE: usize = 128;
/// The first is where the last update was.
const LINES: usize = 384;
/// Files of the runs before kept beside it.
const KEPT: usize = 3;
/// Where the update is ([`at`]), at the end of the first line.
const WHERE: usize = 48;

struct Steps {
    /// `LINES` lines of `LINE` bytes, mapped until the process ends.
    lines: usize,
    next: AtomicUsize,
}

static STEPS: OnceLock<Option<Steps>> = OnceLock::new();

/// Text cut to its room, with no use of the heap: a line may be of a thread that is failing.
struct Cut<const N: usize> {
    text: [u8; N],
    len: usize,
}

impl<const N: usize> Cut<N> {
    fn of(text: fmt::Arguments) -> Self {
        let mut cut = Self { text: [b' '; N], len: 0 };
        let _ = cut.write_fmt(text);
        cut
    }
}

impl<const N: usize> fmt::Write for Cut<N> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for c in s.chars() {
            let Some(place) = self.text.get_mut(self.len) else { return Err(fmt::Error) };
            *place = if c.is_ascii() && !c.is_ascii_control() { c as u8 } else { b'?' };
            self.len += 1;
        }
        Ok(())
    }
}

/// The time of day, UTC as the game's own log.
struct Now;

impl fmt::Display for Now {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let s = since.as_secs() % 86_400;
        write!(f, "{:02}:{:02}:{:02}.{:03}", s / 3600, s / 60 % 60, s % 60, since.subsec_millis())
    }
}

impl Steps {
    /// The file `path`, new; those of the runs before are kept beside it.
    fn open(path: &Path) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        let older = |n: usize| path.with_extension(format!("{n}.txt"));
        for n in (1..KEPT).rev() {
            let _ = std::fs::rename(older(n), older(n + 1));
        }
        if path.exists() {
            // (Another game that runs keeps its own.)
            std::fs::rename(path, older(1)).ok()?;
        }
        let file = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(path).ok()?;
        file.set_len((LINE * LINES) as u64).ok()?;
        // SAFETY: a mapping of the file just made, as long as it is; the view keeps both open.
        let lines = unsafe {
            let mapping =
                CreateFileMappingW(file.as_raw_handle(), std::ptr::null(), PAGE_READWRITE, 0, 0, std::ptr::null());
            if mapping.is_null() {
                return None;
            }
            MapViewOfFile(mapping, FILE_MAP_WRITE, 0, 0, LINE * LINES).Value as usize
        };
        if lines == 0 {
            return None;
        }
        let steps = Self { lines, next: AtomicUsize::new(0) };
        for i in 0..LINES {
            steps.put(i * LINE, &[b' '; LINE - 1]);
            steps.put(i * LINE + LINE - 1, b"\n");
        }
        steps.update(0);
        Some(steps)
    }

    /// Stores `bytes` at `at`, which is inside the file.
    fn put(&self, at: usize, bytes: &[u8]) {
        assert!(at + bytes.len() <= LINE * LINES);
        // SAFETY: inside the view. Two threads may write the same bytes, a line that comes round while it is written: it
        // is then a mix of the two, and nothing reads it here.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (self.lines as *mut u8).add(at), bytes.len()) };
    }

    fn said(&self, text: fmt::Arguments) {
        let line = 1 + self.next.fetch_add(1, Ordering::Relaxed) % (LINES - 1);
        // SAFETY: no arguments.
        let thread = unsafe { GetCurrentThreadId() };
        self.put(line * LINE, &Cut::<{ LINE - 1 }>::of(format_args!("{Now} [{thread:5}] {text}")).text);
    }

    fn update(&self, number: u64) {
        let text = Cut::<{ LINE - 1 - WHERE }>::of(format_args!("{Now} the title's last update, number {number}, was in: "));
        self.put(0, &text.text);
    }

    fn at(&self, place: &str) {
        self.put(LINE - 1 - WHERE, &Cut::<WHERE>::of(format_args!("{place}")).text);
    }
}

fn steps() -> Option<&'static Steps> {
    STEPS.get()?.as_ref()
}

/// Keeps the steps in the file `path` from now on. Once; without it nothing is written, and nothing is said to be.
pub fn keep_in(path: PathBuf) {
    STEPS.get_or_init(|| Steps::open(&path));
}

/// Something that happened, and is seldom: a line of its own.
pub fn said(text: fmt::Arguments) {
    if let Some(steps) = steps() {
        steps.said(text);
    }
}

/// The title's update of this number begins.
pub fn update(number: u64) {
    if let Some(steps) = steps() {
        steps.update(number);
    }
}

/// Where the update is now, said before what may not come back; the next one takes its place.
pub fn at(place: &str) {
    if let Some(steps) = steps() {
        steps.at(place);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("leonida-last-steps-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// The child: some steps, and then it is ended as from outside, with nothing closed or written out.
    fn steps_then_ended(path: PathBuf) -> ! {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        keep_in(path);
        update(41);
        update(42);
        at("the world around");
        said(format_args!("the player died"));
        at("the characters");
        // SAFETY: ends this process.
        unsafe { TerminateProcess(GetCurrentProcess(), 9) };
        unreachable!("the process was ended");
    }

    #[test]
    fn the_last_steps_are_there_after_the_process_was_ended() {
        const CHILD: &str = "LEONIDA_TEST_LAST_STEPS";
        if let Some(path) = std::env::var_os(CHILD) {
            steps_then_ended(path.into());
        }
        let folder = folder("ended");
        let path = folder.join("last-steps.txt");
        for run in 1..=KEPT + 2 {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--test-threads=1"])
                .env(CHILD, &path)
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(9));
            // Each run has a file, up to those kept.
            assert_eq!(std::fs::read_dir(&folder).unwrap().count(), run.min(KEPT + 1));
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_dir_all(&folder);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!((lines.len(), text.len()), (LINES, LINE * LINES));
        let first = lines[0].trim_end();
        assert!(first.contains("update, number 42, was in: ") && first.ends_with(" the characters"), "{first:?}");
        assert!(lines[1].trim_end().ends_with("] the player died") && lines[2].trim().is_empty(), "{:?}", &lines[..3]);
    }

    #[test]
    fn a_long_or_foreign_text_stays_in_its_line_and_the_oldest_goes() {
        let folder = folder("lines");
        let path = folder.join("last-steps.txt");
        let steps = Steps::open(&path).unwrap();
        for i in 0..LINES {
            steps.said(format_args!("step {i} é\n{}", "x".repeat(300)));
        }
        steps.at(&"y".repeat(300));
        let text = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_dir_all(&folder);
        let lines: Vec<&[u8]> = text.split_inclusive(|b| *b == b'\n').collect();
        assert!(text.is_ascii() && lines.len() == LINES && lines.iter().all(|l| l.len() == LINE));
        let says = |line: usize, what: &str| String::from_utf8_lossy(lines[line]).contains(what);
        assert!(says(0, "yyy") && says(1, &format!("step {} ??xxx", LINES - 1)) && says(2, "step 1 ??xxx"));
    }

    #[test]
    fn nothing_is_written_before_it_is_told_where() {
        // (No other test tells this process.)
        said(format_args!("nobody hears"));
        update(1);
        at("nowhere");
        assert!(steps().is_none());
    }
}
