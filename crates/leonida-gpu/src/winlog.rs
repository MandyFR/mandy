//! What Windows' own log says of the card, read after a loss.
//!
//! The device's own word for a loss is one of three codes. The driver writes more: NVIDIA's names the fault of the shader
//! that stopped it (`Graphics SM Global Exception on (GPC 2, TPC 5, SM 0): Multiple Warp Errors`), Windows that it reset
//! the driver and whose, the PC that it slept or that its bus or memory failed. All of it lies in the System log, which any
//! program may read, and no player thinks of. It is read once, by the thread of `crate::outside`, a moment after the loss.
//!
//! Only events of the display drivers, of sleep, of the hardware's own errors and of drivers being installed are taken,
//! and only a display driver's own words are kept: the others are a name, a number and a time.

use std::ffi::c_void;

#[link(name = "wevtapi")]
unsafe extern "system" {
    fn EvtQuery(session: isize, path: *const u16, query: *const u16, flags: u32) -> isize;
    fn EvtNext(results: isize, many: u32, events: *mut isize, timeout: u32, flags: u32, got: *mut u32) -> i32;
    #[rustfmt::skip]
    fn EvtRender(context: isize, event: isize, flags: u32, size: u32, buffer: *mut c_void, used: *mut u32, properties: *mut u32) -> i32;
    fn EvtClose(object: isize) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLastError() -> u32;
}

const QUERY_CHANNEL: u32 = 1;
const NEWEST_FIRST: u32 = 0x200;
const RENDER_XML: u32 = 1;
/// Events looked at, at most: a driver that fails writes some twenty at once.
const LOOKED_AT: usize = 400;
/// Lines given, at most.
const LINES: usize = 16;

/// What an event is of, where it is one that is taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    /// A display driver, or Windows about one: its words are kept.
    Driver,
    Sleep,
    Hardware,
    Installed,
}

impl Of {
    fn event(provider: &str, id: u32) -> Option<Of> {
        let name = provider.to_ascii_lowercase();
        // `Display` 4101: the driver stopped answering and was started again. The others are the makers' drivers.
        if name == "display" || ["nvlddmkm", "amdkmd", "amdwddm", "amduw", "igfx", "igdkmd"].iter().any(|d| name.starts_with(d)) {
            return Some(Of::Driver);
        }
        match (name.as_str(), id) {
            ("microsoft-windows-dxgkrnl", _) => Some(Of::Driver),
            ("microsoft-windows-kernel-power", 41 | 42 | 107 | 506 | 507) => Some(Of::Sleep),
            ("microsoft-windows-whea-logger", _) => Some(Of::Hardware),
            ("microsoft-windows-userpnp", 20001 | 20003) | ("microsoft-windows-windowsupdateclient", 19 | 43) => Some(Of::Installed),
            _ => None,
        }
    }

    fn words(self) -> &'static str {
        match self {
            Of::Driver => "display driver",
            Of::Sleep => "sleep or power",
            Of::Hardware => "hardware error",
            Of::Installed => "a driver or an update installed",
        }
    }
}

/// The text between `open` and `close` in `text`, and what follows.
fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<(&'a str, &'a str)> {
    let from = &text[text.find(open)? + open.len()..];
    let to = from.find(close)?;
    Some((&from[..to], &from[to + close.len()..]))
}

/// The line for an event as Windows gives it in XML; `None` for one that is not taken.
fn line(xml: &str) -> Option<String> {
    let provider = between(xml, "<Provider Name='", "'")?.0;
    let (_, id) = between(xml, "<EventID", ">")?;
    let id: u32 = id.split('<').next()?.trim().parse().ok()?;
    let of = Of::event(provider, id)?;
    // (Its day is the log's own; to the thousandth, as in the log's other lines, and UTC as they are.)
    let time = between(xml, "SystemTime='", "'")?.0.split('T').nth(1)?.get(..12)?;
    let mut text = format!("{time}Z {provider} {id} ({})", of.words());
    if of == Of::Driver {
        let mut rest = xml;
        let mut words = Vec::new();
        while let Some((data, left)) = between(rest, "<Data>", "</Data>") {
            rest = left;
            // (Which display, by its number.)
            if !data.starts_with(r"\Device\") && !data.trim().is_empty() {
                words.push(data.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"));
            }
        }
        let words: String = words.join(", ").chars().filter(|c| !c.is_control()).take(200).collect();
        if !words.is_empty() {
            text.push_str(": ");
            text.push_str(&words);
        }
    }
    Some(text)
}

/// `lines`, newest first, as they are said: oldest first, one that comes again right after counted, and no more than
/// [`LINES`], of the last ones.
fn told(lines: Vec<String>) -> Vec<String> {
    let mut told: Vec<(String, u32)> = Vec::new();
    for line in lines {
        // (The time is what differs.)
        let same = |other: &str| other.split_once("Z ").map(|t| t.1) == line.split_once("Z ").map(|t| t.1);
        match told.iter_mut().find(|t| same(&t.0)) {
            Some((first, times)) => (*first, *times) = (line, *times + 1),
            None => told.push((line, 1)),
        }
    }
    let left = told.len().saturating_sub(LINES);
    told.truncate(LINES);
    let mut told: Vec<String> =
        told.into_iter().rev().map(|(line, times)| if times > 1 { format!("{line} ({times} times)") } else { line }).collect();
    if left > 0 {
        told.insert(0, format!("{left} older kinds of event left out"));
    }
    told
}

/// What the System log has of the card, of sleep and of the hardware in the last `seconds`, oldest first; the error's number
/// where it could not be asked.
pub(crate) fn of_the_card(seconds: u32) -> Result<Vec<String>, u32> {
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let query = wide(&format!("*[System[TimeCreated[timediff(@SystemTime) <= {}]]]", u64::from(seconds) * 1000));
    let mut lines = Vec::new();
    // SAFETY: strings that end in a zero and live through the calls; each object is closed once; the buffer is as long as is
    // said, in bytes.
    unsafe {
        let results = EvtQuery(0, wide("System").as_ptr(), query.as_ptr(), QUERY_CHANNEL | NEWEST_FIRST);
        if results == 0 {
            return Err(GetLastError());
        }
        let mut buffer = vec![0u16; 32 << 10];
        for _ in 0..LOOKED_AT {
            let (mut event, mut got) = (0isize, 0u32);
            if EvtNext(results, 1, &mut event, 500, 0, &mut got) == 0 || got == 0 {
                break;
            }
            let (mut used, mut properties) = (0u32, 0u32);
            let bytes = (buffer.len() * 2) as u32;
            // (One larger than the buffer is none of those that are taken.)
            if EvtRender(0, event, RENDER_XML, bytes, buffer.as_mut_ptr().cast(), &mut used, &mut properties) != 0 {
                let xml = String::from_utf16_lossy(&buffer[..(used as usize / 2).min(buffer.len())]);
                lines.extend(line(&xml));
            }
            EvtClose(event);
        }
        EvtClose(results);
    }
    Ok(told(lines))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An event as Windows writes one.
    fn event(provider: &str, id: u32, time: &str, data: &[&str]) -> String {
        let data: String = data.iter().map(|d| format!("<Data>{d}</Data>")).collect();
        format!(
            "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='{provider}'/><EventID \
             Qualifiers='49322'>{id}</EventID><Version>0</Version><Level>2</Level><TimeCreated SystemTime='2026-12-25T{time}Z'/>\
             <Computer>the-name-of-a-pc</Computer><Security/></System><EventData>{data}</EventData></Event>"
        )
    }

    #[test]
    fn the_drivers_words_are_kept_and_of_the_others_the_number_alone() {
        let xml = event("nvlddmkm", 13, "06:32:40.9828775", &[r"\Device\Video3", "Graphics Exception: ESR 0x1=0x2 &amp; more"]);
        assert_eq!(line(&xml).unwrap(), "06:32:40.982Z nvlddmkm 13 (display driver): Graphics Exception: ESR 0x1=0x2 & more");
        let xml = event("Display", 4101, "17:56:24.4000000", &["amdwddmg", ""]);
        assert_eq!(line(&xml).unwrap(), "17:56:24.400Z Display 4101 (display driver): amdwddmg");
        let xml = event("Microsoft-Windows-UserPnp", 20001, "17:56:01.0000000", &["the name of a device"]);
        assert_eq!(line(&xml).unwrap(), "17:56:01.000Z Microsoft-Windows-UserPnp 20001 (a driver or an update installed)");
        for (provider, id) in [("Service Control Manager", 7036), ("Microsoft-Windows-Kernel-Power", 172), ("DCOM", 10016)] {
            assert_eq!(line(&event(provider, id, "17:56:01.0000000", &["somebody's"])), None);
        }
        for broken in ["", "<Event>", "<Provider Name='Display'/><EventID>x</EventID>", "<Provider Name='Display'/><EventID>4101"] {
            assert_eq!(line(broken), None, "{broken}");
        }
    }

    #[test]
    fn what_comes_again_is_counted_and_the_oldest_kinds_are_left_out() {
        // Newest first, as they are read.
        let lines = [("40.990", 153, "GPU"), ("40.982", 13, "Warp"), ("40.981", 13, "ESR"), ("40.980", 13, "Warp")];
        let lines = lines.map(|(s, id, words)| line(&event("nvlddmkm", id, &format!("06:32:{s}0000"), &[words])).unwrap());
        assert_eq!(
            told(lines.to_vec()),
            [
                "06:32:40.981Z nvlddmkm 13 (display driver): ESR",
                "06:32:40.980Z nvlddmkm 13 (display driver): Warp (2 times)",
                "06:32:40.990Z nvlddmkm 153 (display driver): GPU",
            ]
        );
        let many = told((0..40).map(|n| format!("06:32:40.{:03}Z driver {n}", 999 - n)).collect());
        assert_eq!((many.len(), many[0].as_str()), (LINES + 1, "24 older kinds of event left out"));
        assert!(many.last().unwrap().ends_with("driver 0"), "the newest last");
    }

    /// This PC's own log: read, whatever it has, in little time.
    #[test]
    fn the_log_of_this_pc_is_read() {
        let begun = std::time::Instant::now();
        let lines = of_the_card(30 * 24 * 3600).expect("the System log is there for any program");
        assert!(lines.len() <= LINES + 1);
        assert!(begun.elapsed() < std::time::Duration::from_secs(20));
        eprintln!("{lines:#?} in {:?}", begun.elapsed());
    }
}
