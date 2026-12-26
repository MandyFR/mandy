//! What happened around the game lately, for the report of a lost card (`LEONIDA_OUTSIDE_EVENTS`, on by default).
//!
//! A lost card is looked for in what the game sent to it. Of four losses reported on one day two came with something else
//! that no line named. One card drew the title's pause menu, 129 draws a frame at a quarter of its time, for as long as the
//! log goes back; in the tenth of a second in which it stopped, Windows had the title set up its sound four times, as when
//! devices come and go, and the code of the loss was the one that blames another program (`DXGI_ERROR_DEVICE_RESET`). The
//! other stood some seven seconds after the game's window had lost the front, which only its frame generation told.
//!
//! So a thread of ours with a window that is never shown keeps, with its time, what Windows tells every program: the
//! display changed or was turned off or on, devices came or went, the PC went to sleep or came back, the session was locked,
//! another window took the front of the game's. What the layer knows itself comes to the same list ([`note`], [`drew`]): the
//! title's sound set up again, a setting changed, the title in a menu or back in the world. Each is said in the log a moment
//! after, and all of the last minutes again, with how long before, where the card stands or is lost. No other program is
//! named, nor any device.
//!
//! The same thread then reads what Windows' own log says of the display driver ([`crate::winlog`]): it is written a moment
//! after the loss, and the thread that reports the loss must not wait for it.
//!
//! It asks NVIDIA's driver by how much the card's clocks were raised, too ([`crate::cardclock`]).
//!
//! The thread sleeps between two events. `LEONIDA_OUTSIDE_EVENTS=0`: neither thread nor list.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::fmt::Write;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

/// Events kept.
const MOST: usize = 48;
/// The same thing again within this long is one event, in microseconds.
const SAME_US: u64 = 3_000_000;
/// An event is said once it has been quiet for this long.
const QUIET_US: u64 = 1_000_000;
/// What the report of a loss goes back to.
const REPORTED_US: u64 = 60 * 60 * 1_000_000;

struct Event {
    what: Cow<'static, str>,
    /// The first and the last time, in microseconds of the process's clock, and how many times.
    first: u64,
    last: u64,
    times: u32,
    said: bool,
}

impl Event {
    fn text(&self) -> String {
        let mut text = self.what.to_string();
        if self.times > 1 {
            let _ = write!(text, " ({} times in {} ms)", self.times, (self.last - self.first) / 1000);
        }
        text
    }
}

struct Lately(VecDeque<Event>);

impl Lately {
    fn note(&mut self, what: Cow<'static, str>, now: u64) {
        // Two kinds that come by turns are two events, not a list full of them.
        if let Some(event) = self.0.iter_mut().rev().take(6).find(|e| e.what == what && now.saturating_sub(e.last) < SAME_US) {
            (event.last, event.times) = (now, event.times + 1);
            return;
        }
        if self.0.len() >= MOST {
            self.0.pop_front();
        }
        self.0.push_back(Event { what, first: now, last: now, times: 1, said: false });
    }

    /// The events to say now, oldest first.
    fn due(&mut self, now: u64) -> Vec<String> {
        let quiet = |e: &&mut Event| !e.said && now.saturating_sub(e.last) >= QUIET_US;
        self.0
            .iter_mut()
            .filter(quiet)
            .map(|e| {
                e.said = true;
                e.text()
            })
            .collect()
    }

    /// The events of the last `within`, oldest first, each with how long before `now` it began.
    fn before(&self, now: u64, within: u64) -> Vec<String> {
        let ago = |e: &Event| now.saturating_sub(e.first);
        self.0.iter().filter(|e| now.saturating_sub(e.last) < within).map(|e| format!("{:.1} s before: {}", ago(e) as f64 / 1e6, e.text())).collect()
    }
}

static LATELY: Mutex<Lately> = Mutex::new(Lately(VecDeque::new()));

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_OUTSIDE_EVENTS"))
}

/// Notes that `what` happened now. The list is held for a moment and never while anything is written.
pub fn note(what: impl Into<Cow<'static, str>>) {
    if on() {
        LATELY.lock().unwrap_or_else(|e| e.into_inner()).note(what.into(), crate::host::now_us());
    }
}

/// Says the events that have been quiet for a moment: from the thread that watches for stalls, ten times a second.
pub(crate) fn say_due() {
    if !on() {
        return;
    }
    let due = LATELY.lock().unwrap_or_else(|e| e.into_inner()).due(crate::host::now_us());
    for text in due {
        tracing::info!("around the game: {text}");
    }
}

/// The events of the last hour, for the report of a lost card or of one that stands: `None` where another thread has the
/// list, which a report does not wait for.
pub(crate) fn lately() -> Option<Vec<String>> {
    let list = match LATELY.try_lock() {
        Ok(list) => list,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return None,
    };
    Some(list.before(crate::host::now_us(), REPORTED_US))
}

/// One line of the events of the last hour.
pub(crate) fn said() -> String {
    match lately() {
        None => "around the game: not known, another thread holds the list".to_owned(),
        Some(_) if !on() => "around the game: not looked at (LEONIDA_OUTSIDE_EVENTS=0)".to_owned(),
        Some(events) if events.is_empty() => "around the game: nothing in the last hour".to_owned(),
        Some(events) => format!("around the game in the last hour, newest last: {}", events.join("; ")),
    }
}

/// A frame of fewer draws is one of a menu, a map or a loading (`crate::cardawake` has the figures of our players' logs).
const LIGHT: u64 = 650;
/// So many frames in a row, before the title is taken to be somewhere else: not the frames of a cut to black.
const FRAMES: u32 = 60;

/// Where the title is, by what it draws.
struct Place {
    /// 0 not known, 1 something light, 2 the world.
    now: AtomicU8,
    /// Frames in a row that say otherwise.
    other: AtomicU32,
}

impl Place {
    const fn new() -> Place {
        Place { now: AtomicU8::new(0), other: AtomicU32::new(0) }
    }

    /// One frame more, of `draws`: the place it is in from here on, if that changed.
    fn drew(&self, draws: u64) -> Option<&'static str> {
        let here = if draws < LIGHT { 1 } else { 2 };
        if self.now.load(Relaxed) == here {
            self.other.store(0, Relaxed);
            return None;
        }
        let frames = self.other.load(Relaxed) + 1;
        self.other.store(frames, Relaxed);
        if frames < FRAMES {
            return None;
        }
        self.other.store(0, Relaxed);
        self.now.store(here, Relaxed);
        Some(if here == 1 { "the title draws a menu, a map or a loading" } else { "the title draws the world" })
    }
}

/// The title presented a frame of `draws`: told by the one thread that presents.
pub(crate) fn drew(draws: u64) {
    static PLACE: Place = Place::new();
    if let Some(place) = PLACE.drew(draws) {
        note(format!("{place} ({draws} draws a frame)"));
    }
}

/// The number of the watching thread, for a message (0: it does not run).
static WATCHER: AtomicU32 = AtomicU32::new(0);
/// Whether Windows' log has been read since the card was lost.
static READ: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// How long after a loss Windows' log is read, and how far back.
const WRITTEN_BY: Duration = Duration::from_millis(1500);
const LOG_SECONDS: u32 = 180;

/// The card is lost: the watching thread reads what Windows wrote of it, in a moment. Waits for nothing.
pub(crate) fn card_lost() {
    use windows_sys::Win32::Foundation::GetLastError;
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let thread = WATCHER.load(Relaxed);
        // SAFETY: a message to a thread of ours, that waits for nothing.
        if thread == 0 || unsafe { watch::PostThreadMessageW(thread, watch::CARD_LOST, 0, 0) } == 0 {
            // SAFETY: a plain query.
            tracing::warn!(thread, error = unsafe { GetLastError() }, "Windows' log is not read: no thread for it");
            *READ.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
        }
    });
}

/// Waits for what [`card_lost`] asked for, `most` at the longest: the end of the process would cut it off.
pub fn windows_log_said(most: Duration) {
    if WATCHER.load(Relaxed) == 0 {
        return;
    }
    let read = READ.0.lock().unwrap_or_else(|e| e.into_inner());
    let _ = READ.1.wait_timeout_while(read, most, |read| !*read);
}

fn read_windows_log() {
    std::thread::sleep(WRITTEN_BY);
    match crate::winlog::of_the_card(LOG_SECONDS) {
        Ok(lines) if lines.is_empty() => {
            tracing::error!("Windows' log: nothing of the display driver, of sleep or of the hardware in the last {LOG_SECONDS} s");
        }
        Ok(lines) => {
            for line in lines {
                tracing::error!("Windows' log: {line}");
            }
        }
        Err(error) => tracing::warn!(error, "Windows' log could not be read"),
    }
    *READ.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
    READ.1.notify_all();
}

/// Starts the watching thread, once.
pub(crate) fn start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    if !on() {
        return;
    }
    ONCE.call_once(|| {
        let made = std::thread::Builder::new().name("leonida-outside".into()).spawn(|| {
            // SAFETY: a window of this thread's own, whose messages it takes for as long as the process lives.
            if let Err(error) = unsafe { watch::run() } {
                tracing::warn!(error, "around the game: what Windows tells is not kept");
            }
        });
        if let Err(error) = made {
            tracing::warn!(%error, "around the game: no thread to keep what Windows tells");
        }
    });
}

/// Power settings Windows tells of: whether the display is on (`GUID_CONSOLE_DISPLAY_STATE`).
const DISPLAY_STATE: watch::Guid = watch::Guid(0x6FE6_9556, 0x704A, 0x47A0, [0x8F, 0x24, 0xC2, 0x8D, 0x93, 0x6F, 0xDA, 0x47]);

/// The display's state as Windows told it last (`u32::MAX`: not yet; it tells the present one at once).
struct Display(AtomicU32);
static DISPLAY: Display = Display(AtomicU32::new(u32::MAX));

impl Display {
    fn is(&self, state: u32) -> Option<&'static str> {
        let before = self.0.swap(state, Relaxed);
        if before == state || before == u32::MAX {
            return None;
        }
        match state {
            0 => Some("Windows turned the display off"),
            1 => Some("Windows turned the display on"),
            2 => Some("Windows dimmed the display"),
            _ => None,
        }
    }
}

/// Whose window is in front: 0 not known, 1 the game's, 2 another program's.
struct Front(AtomicU8);
static FRONT: Front = Front(AtomicU8::new(0));

impl Front {
    fn is(&self, ours: bool) -> Option<&'static str> {
        let now = if ours { 1 } else { 2 };
        match (self.0.swap(now, Relaxed), now) {
            (1, 2) => Some("another window took the front of the game's"),
            (2, 1) => Some("the game's window is in front again"),
            _ => None,
        }
    }
}

/// What a message that Windows sends to every window says, as far as it is kept: `wparam`, the low and the high word of
/// `lparam`.
fn told(message: u32, wparam: usize, [low, high]: [u32; 2]) -> Option<Cow<'static, str>> {
    Some(match (message, wparam) {
        (watch::WM_DISPLAYCHANGE, _) => format!("the display changed, to {low}x{high}").into(),
        // (A list of devices that changed: which one, nobody says.)
        (watch::WM_DEVICECHANGE, 7) => "a device of the PC came, went or started again".into(),
        (watch::WM_POWERBROADCAST, 4) => "the PC goes to sleep".into(),
        (watch::WM_POWERBROADCAST, 0x12) => "the PC is back from sleep".into(),
        (watch::WM_WTSSESSION_CHANGE, 7) => "the session was locked".into(),
        (watch::WM_WTSSESSION_CHANGE, 8) => "the session was unlocked".into(),
        (watch::WM_WTSSESSION_CHANGE, 1..=4) => "the session changed its screen (another user, or a remote one)".into(),
        _ => return None,
    })
}

mod watch {
    use super::{AtomicU64, DISPLAY, DISPLAY_STATE, FRONT, Relaxed, WATCHER, note, read_windows_log, told};
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(super) struct Guid(pub(super) u32, pub(super) u16, pub(super) u16, pub(super) [u8; 8]);

    #[repr(C)]
    struct PowerSetting {
        what: Guid,
        bytes: u32,
        value: u32,
    }

    #[repr(C)]
    struct Class {
        style: u32,
        proc: unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
        class_extra: i32,
        window_extra: i32,
        instance: isize,
        icon: isize,
        cursor: isize,
        brush: isize,
        menu: *const u16,
        name: *const u16,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Message {
        window: isize,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        at: [i32; 2],
        private: u32,
    }

    type Foreground = unsafe extern "system" fn(isize, u32, isize, i32, i32, u32, u32);

    // (By hand: a feature more of the bindings would build them again for every tree that shares them.)
    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassW(class: *const Class) -> u16;
        #[rustfmt::skip]
        fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: isize, menu: isize, instance: isize, param: *const c_void) -> isize;
        fn DefWindowProcW(window: isize, message: u32, wparam: usize, lparam: isize) -> isize;
        fn GetMessageW(message: *mut Message, window: isize, first: u32, last: u32) -> i32;
        fn DispatchMessageW(message: *const Message) -> isize;
        pub(super) fn PostThreadMessageW(thread: u32, message: u32, wparam: usize, lparam: isize) -> i32;
        fn RegisterPowerSettingNotification(window: isize, what: *const Guid, flags: u32) -> isize;
        fn RegisterSuspendResumeNotification(window: isize, flags: u32) -> isize;
        #[rustfmt::skip]
        fn SetWinEventHook(first: u32, last: u32, module: isize, proc: Foreground, process: u32, thread: u32, flags: u32) -> isize;
        fn GetForegroundWindow() -> isize;
        fn GetWindowThreadProcessId(window: isize, process: *mut u32) -> u32;
    }
    #[link(name = "wtsapi32")]
    unsafe extern "system" {
        fn WTSRegisterSessionNotification(window: isize, flags: u32) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> isize;
        fn GetCurrentThreadId() -> u32;
        fn GetLastError() -> u32;
    }

    pub(super) const WM_DISPLAYCHANGE: u32 = 0x007E;
    pub(super) const WM_DEVICECHANGE: u32 = 0x0219;
    pub(super) const WM_POWERBROADCAST: u32 = 0x0218;
    pub(super) const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
    const PBT_POWERSETTINGCHANGE: usize = 0x8013;
    /// To the thread: the card is lost (`WM_APP`).
    pub(super) const CARD_LOST: u32 = 0x8000;
    const WS_POPUP: u32 = 0x8000_0000;
    const WS_EX_TOOLWINDOW: u32 = 0x80;
    const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
    const EVENT_SYSTEM_FOREGROUND: u32 = 3;
    const EVENT_SYSTEM_DESKTOPSWITCH: u32 = 0x20;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn ours(window: isize) -> bool {
        let mut process = 0;
        // SAFETY: a plain query, which sends the window no message.
        unsafe { GetWindowThreadProcessId(window, &mut process) };
        process == std::process::id()
    }

    /// Takes what Windows tells every top-level window, until the process ends. The window is never shown, and the thread
    /// that has it is never held by the game: Windows would wait for it with every message it sends to all.
    pub(super) unsafe fn run() -> Result<(), u32> {
        // SAFETY: the window, its class and the registrations are this thread's; the strings live through the calls.
        unsafe {
            let (class, title) = (wide("LeonidaOutside"), wide(""));
            let instance = GetModuleHandleW(std::ptr::null());
            #[rustfmt::skip]
            RegisterClassW(&Class {
                style: 0, proc: on_message, class_extra: 0, window_extra: 0, instance, icon: 0, cursor: 0, brush: 0,
                menu: std::ptr::null(), name: class.as_ptr(),
            });
            #[rustfmt::skip]
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class.as_ptr(), title.as_ptr(), WS_POPUP, 0, 0, 0, 0, 0, 0, instance,
                std::ptr::null(),
            );
            if window == 0 {
                return Err(GetLastError());
            }
            // Each for itself: a system without one of them (Wine) still tells the rest.
            RegisterPowerSettingNotification(window, &DISPLAY_STATE, 0);
            RegisterSuspendResumeNotification(window, 0);
            WTSRegisterSessionNotification(window, 0);
            for event in [EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_DESKTOPSWITCH] {
                SetWinEventHook(event, event, 0, on_front, 0, 0, 0);
            }
            FRONT.is(ours(GetForegroundWindow()));
            WATCHER.store(GetCurrentThreadId(), Relaxed);
            crate::cardclock::look();
            let mut message = Message::default();
            while GetMessageW(&mut message, 0, 0, 0) > 0 {
                if message.window == 0 && message.message == CARD_LOST {
                    read_windows_log();
                    continue;
                }
                DispatchMessageW(&message);
            }
            Ok(())
        }
    }

    unsafe extern "system" fn on_front(_: isize, event: u32, window: isize, _: i32, _: i32, _: u32, _: u32) {
        let what = match event {
            EVENT_SYSTEM_DESKTOPSWITCH => Some("Windows switched to its own screen (a lock, a question for rights) or back"),
            _ => FRONT.is(ours(window)),
        };
        if let Some(what) = what {
            note(what);
            // Back from another window, which may have been the one that sets the card's clocks.
            if FRONT.0.load(Relaxed) == 1 {
                crate::cardclock::look();
            }
        }
    }

    unsafe extern "system" fn on_message(window: isize, message: u32, wparam: usize, lparam: isize) -> isize {
        if message == WM_POWERBROADCAST && wparam == PBT_POWERSETTINGCHANGE && lparam != 0 {
            // SAFETY: Windows' own structure, for the length of the call; read a field at a time once its size is known.
            let state = unsafe {
                let setting = &*(lparam as *const PowerSetting);
                (setting.what == DISPLAY_STATE && setting.bytes == 4).then_some(setting.value)
            };
            if let Some(what) = state.and_then(|state| DISPLAY.is(state)) {
                note(what);
            }
        } else if let Some(what) = told(message, wparam, [lparam as u32 & 0xFFFF, lparam as u32 >> 16 & 0xFFFF]) {
            TOLD.fetch_add(1, Relaxed);
            note(what);
        }
        // SAFETY: the message as it came.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    /// Messages kept so far (the tests).
    pub(super) static TOLD: AtomicU64 = AtomicU64::new(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u64 = 1_000_000;

    #[test]
    fn a_burst_is_one_event_and_each_is_said_once_when_it_is_over() {
        let mut list = Lately(VecDeque::new());
        // As a card was lost: devices come and go while the title sets its sound up again, by turns.
        for n in 0..4u64 {
            list.note("the sound".into(), 10 * S + n * 180_000);
            list.note("a device".into(), 10 * S + n * 180_000 + 90_000);
        }
        assert_eq!(list.0.len(), 2);
        assert!(list.due(11 * S).is_empty(), "not over yet");
        assert_eq!(list.due(12 * S), ["the sound (4 times in 540 ms)", "a device (4 times in 540 ms)"]);
        assert!(list.due(20 * S).is_empty(), "said once");
        // The report of the loss, 4.1 s after the last submission.
        assert_eq!(
            list.before(14 * S + 166_000, REPORTED_US),
            ["4.2 s before: the sound (4 times in 540 ms)", "4.1 s before: a device (4 times in 540 ms)"]
        );
        // Much later the same is another event, and the one of an hour ago is left out of a report.
        list.note("the sound".into(), 4000 * S);
        assert_eq!(list.0.len(), 3);
        assert_eq!(list.before(4001 * S, REPORTED_US), ["1.0 s before: the sound"]);
    }

    #[test]
    fn the_list_never_grows_past_its_size() {
        let mut list = Lately(VecDeque::new());
        for n in 0..500u64 {
            list.note(format!("event {n}").into(), n * 10 * S);
        }
        assert_eq!(list.0.len(), MOST);
        assert!(list.before(5000 * S, REPORTED_US).last().unwrap().ends_with("event 499"));
    }

    /// The frames of the report's card: a menu of 129 draws, and of one that opens it from the world.
    #[test]
    fn the_title_goes_to_a_menu_and_back_and_a_cut_to_black_is_neither() {
        let place = Place::new();
        let play = |draws: u64, frames: u32| (0..frames).filter_map(|_| place.drew(draws)).collect::<Vec<_>>();
        assert_eq!(play(5000, 300), ["the title draws the world"]);
        for _ in 0..50 {
            assert!(play(3, 40).is_empty() && play(5000, 40).is_empty(), "between two shots");
        }
        assert_eq!(play(129, 2400), ["the title draws a menu, a map or a loading"]);
        assert_eq!(play(5000, FRAMES - 1), Vec::<&str>::new());
        assert_eq!(play(5000, 1), ["the title draws the world"]);
    }

    #[test]
    fn what_windows_tells_every_window_is_kept_as_far_as_it_may_touch_the_card() {
        let said = |message, wparam| told(message, wparam, [1920, 1080]);
        assert_eq!(said(watch::WM_DISPLAYCHANGE, 32).unwrap(), "the display changed, to 1920x1080");
        assert!(said(watch::WM_DEVICECHANGE, 7).unwrap().contains("device"));
        assert!(said(watch::WM_DEVICECHANGE, 0x8000).is_none(), "one device, which has an event of its own");
        assert!(said(watch::WM_POWERBROADCAST, 4).unwrap().contains("sleep"));
        assert!(said(watch::WM_POWERBROADCAST, 0xA).is_none(), "each percent of a battery");
        assert!(said(watch::WM_WTSSESSION_CHANGE, 7).unwrap().contains("locked"));
        assert!(said(0x0113, 1).is_none(), "a timer");
    }

    #[test]
    fn the_display_and_the_front_are_said_as_they_change_and_not_at_the_start() {
        let (display, front) = (Display(AtomicU32::new(u32::MAX)), Front(AtomicU8::new(0)));
        assert_eq!([1, 0, 0, 1].map(|state| display.is(state)), [None, Some("Windows turned the display off"), None, Some("Windows turned the display on")]);
        assert_eq!(
            [true, true, false, false, true].map(|ours| front.is(ours)),
            [None, None, Some("another window took the front of the game's"), None, Some("the game's window is in front again")]
        );
    }

    /// The window itself, which is never shown: a message that Windows sends to every window comes to it, and the thread
    /// reads Windows' log when it is told that the card is lost.
    #[test]
    fn the_hidden_window_hears_what_is_sent_to_all_and_the_log_is_read_when_asked() {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn FindWindowW(class: *const u16, title: *const u16) -> isize;
            fn IsWindowVisible(window: isize) -> i32;
            fn SendMessageW(window: isize, message: u32, wparam: usize, lparam: isize) -> isize;
        }
        start();
        let class: Vec<u16> = "LeonidaOutside".encode_utf16().chain([0]).collect();
        let begun = std::time::Instant::now();
        while WATCHER.load(Relaxed) == 0 {
            assert!(begun.elapsed() < Duration::from_secs(20), "the thread does not run");
            std::thread::sleep(Duration::from_millis(5));
        }
        // SAFETY: plain calls; the message is sent to our own window alone.
        unsafe {
            let window = FindWindowW(class.as_ptr(), std::ptr::null());
            assert_ne!(window, 0);
            assert_eq!(IsWindowVisible(window), 0);
            let before = watch::TOLD.load(Relaxed);
            SendMessageW(window, watch::WM_DISPLAYCHANGE, 32, 1080 << 16 | 1920);
            assert!(watch::TOLD.load(Relaxed) > before);
        }
        assert!(lately().unwrap_or_default().iter().any(|e| e.contains("the display changed, to 1920x1080")));
        assert!(said().contains("newest last"));
        card_lost();
        let begun = std::time::Instant::now();
        windows_log_said(Duration::from_secs(30));
        assert!(*READ.0.lock().unwrap(), "read or refused, never left waiting");
        assert!(begun.elapsed() >= WRITTEN_BY / 2 && begun.elapsed() < Duration::from_secs(30));
    }
}
