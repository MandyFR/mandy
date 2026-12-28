//! The "PC latency" events of a frame, for whoever measures from outside: NVIDIA's FrameView and app, PresentMon.
//!
//! Such a program does not know which picture shows what was done with the mouse. A game that wants it to be known says
//! so in Windows' own event tracing, by the format NVIDIA publishes (`pclstats.h` of its Streamline and Reflex kits):
//! where a frame's simulation, its submission and its present begin and end, with the frame's number. For the time an
//! input waits before a frame reads it, the game posts a message to its own window a few times a second and says when,
//! and says which frame was the first to begin behind its arrival (the "ping").
//!
//! Nothing leaves the process while nobody listens: a mark is then one read of a flag, and there is no thread. An
//! event has a number of the frame and of the mark and nothing else. The thread that posts the pings lives while
//! somebody listens and sleeps between them.
//!
//! The marks come from the engines' `reflex.rs`. Where Streamline is told of the frames its own library sends these
//! events, and here only its ping is answered.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

/// The mark that says that a frame is the first to begin behind a ping's arrival (`PC_LATENCY_PING`). The others are
/// the driver's own (`NV_LATENCY_MARKER_TYPE`), 0 to 5.
pub const PING: u32 = 8;

/// What describes the provider and its events: the length of all of it, for an event a byte of tags, the name, and
/// each field's name with its kind (8: 32 bits without a sign, 10: 64).
const PROVIDER: &[u8] = b"\x1f\0PCLStatsTraceLoggingProvider\0";
const INIT: &[u8] = b"\x10\0\0PCLStatsInit\0";
const FLAGS: &[u8] = b"\x18\0\0PCLStatsFlags\0Flags\0\x08";
const INPUT: &[u8] = b"\x18\0\0PCLStatsInput\0MsgId\0\x08";
const MARK: &[u8] = b"\x22\0\0PCLStatsEvent\0Marker\0\x08FrameID\0\x0a";

/// The provider as Windows knows it once it is registered; 0: it is not.
static PROVIDED: AtomicU64 = AtomicU64::new(0);
static LISTENED: AtomicBool = AtomicBool::new(false);
/// The number Windows gave the ping's message; 0: nobody asked for one, no message is taken for a ping.
static MESSAGE: AtomicU32 = AtomicU32::new(0);
/// A ping has come to the window, and no frame has begun since.
static ARRIVED: AtomicBool = AtomicBool::new(false);
/// A frame was marked since the last ping: without marks there is nothing to measure.
static MARKED: AtomicBool = AtomicBool::new(false);
/// The thread that posts them is there.
static PINGS: AtomicBool = AtomicBool::new(false);
static WINDOW: OnceLock<fn() -> usize> = OnceLock::new();

/// Answers pings from here on; `sends`: the events are ours to send too (not Streamline's). `window`: the one the game's
/// input comes to, 0 while there is none. Any number of times.
pub fn begin(sends: bool, window: fn() -> usize) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let _ = WINDOW.set(window);
    if MESSAGE.load(Relaxed) == 0 {
        MESSAGE.store(system::message(), Relaxed);
    }
    if sends && PROVIDED.load(Relaxed) == 0 {
        match system::register() {
            Ok(provided) => {
                PROVIDED.store(provided, Relaxed);
                // (Who listened before was told to us before there was a number to answer by.)
                if listened() {
                    system::write(provided, INIT, &[]);
                }
                tracing::info!("PC latency events: there for a program that asks for them; none does unless a line says so");
            }
            Err(why) => tracing::info!("PC latency events: none: {why}"),
        }
    }
}

/// Whether somebody listens.
#[inline]
pub fn listened() -> bool {
    LISTENED.load(Relaxed)
}

/// Frame `frame` is at `kind` now.
#[inline]
pub fn mark(kind: u32, frame: u64) {
    if listened() {
        told(kind, frame);
    }
}

#[cold]
fn told(kind: u32, frame: u64) {
    system::write(PROVIDED.load(Relaxed), MARK, &[&kind.to_ne_bytes(), &frame.to_ne_bytes()]);
    MARKED.store(true, Relaxed);
    if !PINGS.swap(true, Relaxed) {
        tracing::info!("PC latency events: a program listens; the frames are marked for it");
        if std::thread::Builder::new().name("leonida-latency-ping".into()).spawn(ping).is_err() {
            tracing::warn!("PC latency events: no thread for the pings");
        }
    }
}

/// For the procedure of the game's window: whether `message` is a ping, which goes no further.
#[inline]
pub fn arrived(message: u32) -> bool {
    // (Below are Windows' own messages and programs' private ones.)
    let ping = message >= 0xC000 && message == MESSAGE.load(Relaxed);
    if ping {
        ARRIVED.store(true, Relaxed);
    }
    ping
}

/// A frame begins: whether it is the first since a ping came.
#[inline]
pub fn first_since() -> bool {
    ARRIVED.load(Relaxed) && ARRIVED.swap(false, Relaxed)
}

/// 100 to 299 ms: pings at even intervals would meet the frames at the same place each time.
fn pause(random: u64) -> Duration {
    Duration::from_millis(100 + random % 200)
}

fn ping() {
    use std::hash::{BuildHasher, RandomState};
    let random = RandomState::new();
    for n in 0u64.. {
        std::thread::sleep(pause(random.hash_one(n)));
        if !listened() {
            break;
        }
        let window = WINDOW.get().map_or(0, |window| window());
        // (As the published header does: input goes to the window in front.)
        if MARKED.swap(false, Relaxed) && window != 0 && system::in_front() == window {
            let message = MESSAGE.load(Relaxed);
            system::write(PROVIDED.load(Relaxed), INPUT, &[&message.to_ne_bytes()]);
            system::post(window, message);
        }
    }
    tracing::info!("PC latency events: nobody listens any more");
    PINGS.store(false, Relaxed);
}

#[cfg(windows)]
mod system {
    use std::ffi::c_void;
    use std::sync::atomic::Ordering::Relaxed;

    use super::{FLAGS, INIT, LISTENED, PROVIDED, PROVIDER};

    #[repr(C)]
    pub(super) struct Guid(u32, u16, u16, [u8; 8]);

    /// `{0D216F06-82A6-4D49-BC4F-8F38AE56EFAB}`.
    static ID: Guid = Guid(0x0d21_6f06, 0x82a6, 0x4d49, [0xbc, 0x4f, 0x8f, 0x38, 0xae, 0x56, 0xef, 0xab]);

    /// `EVENT_DESCRIPTOR`.
    #[repr(C)]
    struct Described {
        id: u16,
        version: u8,
        channel: u8,
        level: u8,
        opcode: u8,
        task: u16,
        keyword: u64,
    }

    /// An event that brings its own description (channel 11), of the level "information".
    static DESCRIBED: Described = Described { id: 0, version: 0, channel: 11, level: 4, opcode: 0, task: 0, keyword: 0 };

    /// `EVENT_DATA_DESCRIPTOR`; `kind` 0: a value, 1: what describes the event, 2: what describes the provider.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Piece {
        at: u64,
        bytes: u32,
        kind: u32,
    }

    const _: () = assert!(size_of::<Guid>() == 16 && size_of::<Described>() == 16 && size_of::<Piece>() == 16);

    type Told = unsafe extern "system" fn(*const Guid, u32, u8, u64, u64, *const c_void, *mut c_void);

    #[link(name = "advapi32", kind = "raw-dylib")]
    unsafe extern "system" {
        fn EventRegister(id: *const Guid, told: Told, context: *mut c_void, provided: *mut u64) -> u32;
        fn EventSetInformation(provided: u64, class: u32, information: *const c_void, bytes: u32) -> u32;
        fn EventWriteTransfer(
            provided: u64,
            event: *const Described,
            activity: *const Guid,
            related: *const Guid,
            count: u32,
            pieces: *const Piece,
        ) -> u32;
    }

    #[link(name = "user32", kind = "raw-dylib")]
    unsafe extern "system" {
        fn RegisterWindowMessageW(name: *const u16) -> u32;
        fn PostMessageW(window: usize, message: u32, wparam: usize, lparam: isize) -> i32;
        fn GetForegroundWindow() -> usize;
    }

    /// Windows says that somebody begins to listen (1), stops (0), or wants to know how things are (2).
    unsafe extern "system" fn told(_: *const Guid, what: u32, _: u8, _: u64, _: u64, _: *const c_void, _: *mut c_void) {
        let provided = PROVIDED.load(Relaxed);
        match what {
            0 => LISTENED.store(false, Relaxed),
            1 => {
                LISTENED.store(true, Relaxed);
                write(provided, INIT, &[]);
            }
            2 => _ = write(provided, FLAGS, &[&0u32.to_ne_bytes()]),
            _ => {}
        }
    }

    pub(super) fn register() -> Result<u64, String> {
        const TRAITS: u32 = 2;
        let mut provided = 0;
        // SAFETY: a provider of ours for as long as the process lives, whose callback stays as long; then what describes
        // it, which begins with its length.
        unsafe {
            let answer = EventRegister(&ID, told, std::ptr::null_mut(), &mut provided);
            if answer != 0 || provided == 0 {
                return Err(format!("Windows takes no provider ({answer})"));
            }
            let answer = EventSetInformation(provided, TRAITS, PROVIDER.as_ptr().cast(), PROVIDER.len() as u32);
            if answer != 0 {
                tracing::info!("PC latency events: Windows does not take their provider's name ({answer})");
            }
        }
        Ok(provided)
    }

    /// Windows' answer, 0 where all is well (also where nobody listens).
    pub(super) fn write(provided: u64, event: &[u8], values: &[&[u8]]) -> u32 {
        if provided == 0 {
            return 0;
        }
        let piece = |bytes: &[u8], kind| Piece { at: bytes.as_ptr() as u64, bytes: bytes.len() as u32, kind };
        let mut pieces = [piece(&[], 0); 4];
        pieces[0] = piece(PROVIDER, 2);
        pieces[1] = piece(event, 1);
        for (to, value) in pieces[2..].iter_mut().zip(values) {
            *to = piece(value, 0);
        }
        let none = std::ptr::null();
        // SAFETY: as many pieces as are counted, each of memory that lives until the call returns.
        unsafe { EventWriteTransfer(provided, &DESCRIBED, none, none, 2 + values.len().min(2) as u32, pieces.as_ptr()) }
    }

    pub(super) fn message() -> u32 {
        let name: Vec<u16> = "PC_Latency_Stats_Ping\0".encode_utf16().collect();
        // SAFETY: a terminated name.
        unsafe { RegisterWindowMessageW(name.as_ptr()) }
    }

    pub(super) fn post(window: usize, message: u32) {
        // SAFETY: a message without anything in it; Windows takes any number for a window.
        unsafe { PostMessageW(window, message, 0, 0) };
    }

    pub(super) fn in_front() -> usize {
        // SAFETY: takes nothing.
        unsafe { GetForegroundWindow() }
    }
}

#[cfg(not(windows))]
mod system {
    pub(super) fn register() -> Result<u64, String> {
        Err("not on Windows".into())
    }
    pub(super) fn write(_: u64, _: &[u8], _: &[&[u8]]) -> u32 {
        0
    }
    pub(super) fn message() -> u32 {
        0
    }
    pub(super) fn post(_: usize, _: u32) {}
    pub(super) fn in_front() -> usize {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_say_their_length_and_end_as_the_format_has_it() {
        for d in [PROVIDER, INIT, FLAGS, INPUT, MARK] {
            assert_eq!(usize::from(u16::from_le_bytes([d[0], d[1]])), d.len());
        }
        assert!(PROVIDER.ends_with(b"Provider\0") && INIT.ends_with(b"Init\0"));
        assert!(MARK.ends_with(b"\0Marker\0\x08FrameID\0\x0a"));
    }

    #[test]
    fn pings_come_at_uneven_times_as_often_as_the_published_header_has_them() {
        assert_eq!([0, 199, 200, u64::MAX].map(|n| pause(n).as_millis()), [100, 299, 100, 115]);
    }

    /// Windows takes the provider and an event, a ping counts for one frame, and no other message is one. (One test: it is
    /// about the whole process.)
    #[cfg(windows)]
    #[test]
    fn a_ping_belongs_to_the_first_frame_behind_it() {
        assert!(!arrived(0) && !arrived(0xC000), "before anybody asked");
        begin(false, || 0);
        assert_eq!(PROVIDED.load(Relaxed), 0, "Streamline sends the events");
        begin(true, || 0);
        let provided = PROVIDED.load(Relaxed);
        assert_ne!(provided, 0);
        assert_eq!(system::write(provided, MARK, &[&0u32.to_ne_bytes(), &1u64.to_ne_bytes()]), 0);
        begin(true, || 0);
        assert_eq!(PROVIDED.load(Relaxed), provided, "registered once");

        let message = MESSAGE.load(Relaxed);
        assert!(message >= 0xC000);
        assert!(!arrived(message ^ 1) && !arrived(0x0100) && !first_since());
        assert!(arrived(message) && arrived(message));
        assert!(first_since());
        assert!(!first_since(), "the next frame");
    }
}
