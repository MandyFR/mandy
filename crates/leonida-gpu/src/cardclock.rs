//! By how much the card's clocks were raised over the driver's default, for the report of a lost card (NVIDIA).
//!
//! A player's card stopped three times out of three at one place of the story. With the core 250 MHz and the memory
//! 500 MHz over the default it did so whatever was changed in the game; at the default it never did, and other
//! games had run for months with the same setting: ray tracing in the open world asks more of a card than they do. Nothing in
//! the log said that the clocks were raised, and the program the card stood in was looked into for hours.
//!
//! The driver's own management library (`nvml.dll`, in Windows' folder) says it. It is asked at the start, and again when
//! the game's window comes back to the front, which is when a player has just changed it, by the thread of
//! [`crate::outside`]; the report of a loss says what is known and asks nothing. Nothing is ever set. A laptop's maker can
//! raise them too, in the fastest mode of its own program (100 MHz of core on the one this was written on).

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{PCSTR, s, w};

/// What a card's core and memory clocks have been raised by, in MHz (less than 0: lowered).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Raised {
    core: i32,
    memory: i32,
}

/// `nvmlClockOffset_v1_t`: asked with the kind of clock and the performance state, answered with the offset.
#[repr(C)]
struct ClockOffset {
    version: u32,
    kind: u32,
    state: u32,
    offset: i32,
    least: i32,
    most: i32,
}

const VERSION: u32 = size_of::<ClockOffset>() as u32 | 1 << 24;
/// `NVML_CLOCK_GRAPHICS` and `NVML_CLOCK_MEM`.
const CORE: u32 = 0;
const MEMORY: u32 = 2;
/// `NVML_PSTATE_0`: the state a card plays in.
const PLAYING: u32 = 0;

type Init = unsafe extern "C" fn() -> i32;
type Count = unsafe extern "C" fn(*mut u32) -> i32;
type ByIndex = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
type Offsets = unsafe extern "C" fn(*mut c_void, *mut ClockOffset) -> i32;
/// The older way, a function a clock, which newer drivers do not have for every card.
type Offset = unsafe extern "C" fn(*mut c_void, *mut i32) -> i32;

struct Library {
    count: Count,
    by_index: ByIndex,
    offsets: Option<Offsets>,
    older: [Option<Offset>; 2],
}

impl Library {
    /// `None` without the library (another maker's card, Wine) or where it will not start.
    fn open() -> Option<Self> {
        // SAFETY: NVIDIA's library from Windows' own folder, its functions by the names and types of its `nvml.h`.
        unsafe {
            let module = LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let find = |name: PCSTR| GetProcAddress(module, name);
            let init: Init = std::mem::transmute(find(s!("nvmlInit_v2"))?);
            let library = Self {
                count: std::mem::transmute::<_, Count>(find(s!("nvmlDeviceGetCount_v2"))?),
                by_index: std::mem::transmute::<_, ByIndex>(find(s!("nvmlDeviceGetHandleByIndex_v2"))?),
                offsets: find(s!("nvmlDeviceGetClockOffsets")).map(|f| std::mem::transmute::<_, Offsets>(f)),
                older: [s!("nvmlDeviceGetGpcClkVfOffset"), s!("nvmlDeviceGetMemClkVfOffset")]
                    .map(|name| find(name).map(|f| std::mem::transmute::<_, Offset>(f))),
            };
            (init() == 0).then_some(library)
        }
    }

    fn offset(&self, card: *mut c_void, kind: u32) -> Option<i32> {
        if let Some(ask) = self.offsets {
            let mut answer = ClockOffset { version: VERSION, kind, state: PLAYING, offset: 0, least: 0, most: 0 };
            // SAFETY: a card of the library's own and a local of the version it says.
            if unsafe { ask(card, &mut answer) } == 0 {
                return Some(answer.offset);
            }
        }
        let mut offset = 0;
        // SAFETY: as above.
        self.older[usize::from(kind == MEMORY)].filter(|ask| unsafe { ask(card, &mut offset) } == 0).map(|_| offset)
    }

    /// Of every card of theirs in the PC that says it.
    fn raised(&self) -> Vec<Raised> {
        let mut cards = 0;
        // SAFETY: plain queries of the library, which was started, into locals.
        if unsafe { (self.count)(&mut cards) } != 0 {
            return Vec::new();
        }
        (0..cards)
            .filter_map(|i| {
                let mut card = std::ptr::null_mut();
                // SAFETY: as above.
                (unsafe { (self.by_index)(i, &mut card) } == 0).then_some(card)
            })
            .filter_map(|card| Some(Raised { core: self.offset(card, CORE)?, memory: self.offset(card, MEMORY)? }))
            .collect()
    }
}

static KNOWN: Mutex<Vec<Raised>> = Mutex::new(Vec::new());

/// Asks the driver, and keeps what it says. From the thread that hears what happens around the game: it may take some
/// milliseconds, the first time some tens.
pub(crate) fn look() {
    static LIBRARY: OnceLock<Option<Library>> = OnceLock::new();
    let Some(library) = LIBRARY.get_or_init(Library::open) else { return };
    let now = library.raised();
    let before = std::mem::replace(&mut *KNOWN.lock().unwrap_or_else(|e| e.into_inner()), now.clone());
    if let Some(text) = text(&now).filter(|_| now != before) {
        tracing::info!("{text}");
    }
}

/// For the report of a lost card: what is known, `None` where nothing is.
pub(crate) fn said() -> Option<String> {
    text(&KNOWN.try_lock().ok()?)
}

/// (The launcher looks for the first words of the line with raised clocks: `launcher/src-tauri/src/device_removed.rs`.)
fn text(cards: &[Raised]) -> Option<String> {
    let clocks = |r: &Raised| format!("core {:+} MHz, memory {:+} MHz", r.core, r.memory);
    let all = || cards.iter().map(clocks).collect::<Vec<_>>().join("; ");
    match cards {
        [] => None,
        _ if cards.iter().any(|r| r.core > 0 || r.memory > 0) => Some(format!(
            "card clocks raised over the driver's default: {}. A card that runs other games so can stop in this one: try 0 first",
            all()
        )),
        _ if cards.iter().any(|r| r.core < 0 || r.memory < 0) => Some(format!("card clocks lowered under the driver's default: {}", all())),
        _ => Some("card clocks at the driver's default".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raised_clocks_are_named_and_the_default_is_said_to_be() {
        let raised = |core, memory| text(&[Raised { core, memory }]).unwrap();
        assert!(raised(250, 1000).starts_with("card clocks raised over the driver's default: core +250 MHz, memory +1000 MHz. "));
        assert!(raised(-100, 500).starts_with("card clocks raised over the driver's default: core -100 MHz, memory +500 MHz. "));
        assert_eq!(raised(-100, 0), "card clocks lowered under the driver's default: core -100 MHz, memory +0 MHz");
        assert_eq!(raised(0, 0), "card clocks at the driver's default");
        assert_eq!(text(&[]), None);
        let two = text(&[Raised { core: 0, memory: 0 }, Raised { core: 50, memory: 0 }]).unwrap();
        assert!(two.contains("core +0 MHz, memory +0 MHz; core +50 MHz, memory +0 MHz"), "{two}");
    }

    #[test]
    #[ignore = "needs an NVIDIA card"]
    fn the_driver_says_what_the_clocks_were_raised_by() {
        look();
        eprintln!("{:?}", said().expect("the driver's library says it"));
    }
}
