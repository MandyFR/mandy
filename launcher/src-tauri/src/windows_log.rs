//! Where the game was as it ended itself at once, from Windows' own record of it.
//!
//! A program that stops with 0xC0000409 (a fast fail: `__fastfail`, `abort`, a buffer check in a driver or a library) goes
//! past every handler in it, so the game says nothing and a report on it has a code and no place. Windows writes an entry in
//! its Application log for each, which names the module and the offset in it.
//!
//! The file name of the module and the offset are all that is taken: the same entry has the paths, with the player's name
//! in them. The entry is the one of this very process.
// Adapted: see docs/credits.md.

use std::{
    io::Read,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

/// The code of a fast fail.
pub const FAST_FAIL: u32 = 0xC000_0409;

/// How long Windows' log may take to answer: the run is over for the player once it has.
const ANSWERS_WITHIN: Duration = Duration::from_secs(3);
/// The entry may follow the end of the process by a moment.
const LOOKS: u32 = 3;
const BETWEEN: Duration = Duration::from_millis(600);

/// `unhandled exception 0xc0000409 at <module>+0x<offset> …`, as the game says of a crash it sees, for the process `pid` that
/// just ended so and said nothing.
pub fn fast_fail(pid: u32) -> Option<String> {
    for look in 0..LOOKS {
        if look != 0 {
            thread::sleep(BETWEEN);
        }
        // (None for a log that does not answer: asked once.)
        if let Some((module, offset)) = place(&entries()?, pid) {
            return Some(format!("unhandled exception {FAST_FAIL:#x} at {module}+{offset:#x} (read in Windows' own log)"));
        }
    }
    None
}

/// The crashes of the last two minutes in Windows' Application log, the newest first.
fn entries() -> Option<String> {
    const LATELY: &str = "/q:*[System[Provider[@Name='Application Error'] and (EventID=1000) and TimeCreated[timediff(@SystemTime) <= 120000]]]";
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut asked = Command::new(std::path::Path::new(&system).join("System32").join("wevtutil.exe"))
        .args(["qe", "Application", LATELY, "/f:xml", "/rd:true", "/c:16"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .ok()?;
    let mut answer = asked.stdout.take()?;
    let read = thread::spawn(move || {
        let mut said = Vec::new();
        answer.read_to_end(&mut said).map(|_| String::from_utf8_lossy(&said).into_owned()).ok()
    });
    let until = Instant::now() + ANSWERS_WITHIN;
    while asked.try_wait().ok()?.is_none() {
        if Instant::now() >= until {
            let _ = asked.kill();
            let _ = asked.wait();
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
    read.join().ok()?
}

/// The module and the offset of process `pid`'s fast fail in `entries`. The fields have names on Windows 11 and only their
/// order on 10: the program, its version and time stamp, the module, its version and time stamp, the code, the offset, the
/// process.
fn place(entries: &str, pid: u32) -> Option<(String, u64)> {
    const MODULE: usize = 3;
    const CODE: usize = 6;
    const OFFSET: usize = 7;
    const PROCESS: usize = 8;
    let hex = |text: &str| u64::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok();
    entries.split("<Event ").skip(1).find_map(|entry| {
        let fields: Vec<&str> = entry
            .split("<Data")
            .skip(1)
            .filter_map(|data| data.split_once('>')?.1.split_once("</Data>").map(|(text, _)| text))
            .collect();
        let ours = hex(fields.get(PROCESS)?)? == u64::from(pid) && hex(fields[CODE])? == u64::from(FAST_FAIL);
        let module = fields[MODULE].trim().to_ascii_lowercase();
        let plain = (1..=48).contains(&module.len()) && module.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b));
        (ours && plain).then_some((module, hex(fields[OFFSET])?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An entry as Windows 11 writes one (`named`) or 10.
    fn entry(named: bool, module: &str, code: &str, pid: &str) -> String {
        let fields = [
            ("AppName", "leonida.exe"), ("AppVersion", "0.0.0.0"), ("AppTimeStamp", "6950"), ("ModuleName", module),
            ("ModuleVersion", "2.7.30.0"), ("ModuleTimeStamp", "6850"), ("ExceptionCode", code),
            ("FaultingOffset", "000000000004A2F0"), ("ProcessId", pid), ("ProcessCreationTime", "0x1dd95"),
            ("AppPath", r"C:\Users\Jane\Mandy\leonida.exe"), ("ModulePath", r"C:\Users\Jane\Mandy\sl.dlss_g.dll"),
        ];
        let data: String = fields.iter().map(|(name, text)| if named { format!("<Data Name='{name}'>{text}</Data>") } else { format!("<Data>{text}</Data>") }).collect();
        format!("<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><EventID>1000</EventID></System><EventData>{data}</EventData></Event>")
    }

    #[test]
    fn the_place_is_the_one_of_this_process() {
        for named in [true, false] {
            let log = [entry(named, "other.dll", "c0000409", "0x99"), entry(named, "SL.dlss_g.dll", "c0000409", if named { "0x1a2b" } else { "1a2b" })].concat();
            assert_eq!(place(&log, 0x1A2B), Some(("sl.dlss_g.dll".into(), 0x4A2F0)), "{named}");
            assert_eq!(place(&log, 0x77), None);
        }
        assert_eq!(place(&entry(true, "a.dll", "c0000005", "0x1a2b"), 0x1A2B), None, "another end");
    }

    /// Nothing but a file's name leaves the entry, whatever stands in it.
    #[test]
    fn no_path_is_taken_for_a_module() {
        for module in [r"C:\Users\Jane\a.dll", "a&amp;b.dll", "", "Jane's file.dll"] {
            assert_eq!(place(&entry(true, module, "c0000409", "0x1a2b"), 0x1A2B), None, "{module:?}");
        }
        for odd in ["", "<Event ", "<Event ><Data>", "<Event ><Data>a</Data>"] {
            assert_eq!(place(odd, 1), None);
        }
    }

    /// Windows' own log on this PC: it answers in time, with entries that have as many fields as are read.
    #[test]
    fn windows_answers() {
        let entries = entries().expect("an answer in time");
        for entry in entries.split("<Event ").skip(1) {
            assert!(entry.matches("<Data").count() > 8);
        }
    }
}
