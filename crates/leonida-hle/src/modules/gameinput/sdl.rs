//! Host pads through SDL3's gamepad API: XInput's pads, and those XInput
//! does not see, the DualShock 4 and the DualSense over USB and Bluetooth.
//! `SDL3.dll` is loaded at run time from the folder `LEONIDA_SDL_PATH` names,
//! else from beside the executable; without it, or when SDL's gamepads do
//! not start, the pads come from XInput (`super::host`). The keyboard is
//! read as with XInput (`host::keys`).
//!
//! One thread owns SDL. It starts it, then every [`TICK`] ([`IDLE_TICK`] while
//! no pad is open) updates the pads,
//! opens those that came and closes those that went, writes each slot's
//! state into a snapshot, and applies the motor speeds the title asked for.
//! [`Sdl::pad`] reads the snapshot and never calls SDL. Pads take the lowest
//! free slot in the order SDL lists them (the order they connected); a slot
//! is free again when its pad goes. A pad beyond the slots gets one when
//! one is free.
//!
//! SDL has no packet number: the thread counts the changes of each pad's
//! state it sees, and that count stands in for XInput's in the counters and
//! the edge lines ([`super::Packets`]): it rises by more than one between
//! two polls when the pad changed more than once between them.
//!
//! SDL's video subsystem is not started, so SDL makes no window to show;
//! its joystick code makes message-only windows, which no enumeration of
//! windows lists.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};

use super::playstation::{self, Sony, Triggers};
use super::{
    A, B, DOWN, KeyState, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PADS, Packets, PadState, RIGHT,
    RIGHT_SHOULDER, RIGHT_STICK, Rumbler, Source, UP, VIEW, X, Y, host, lock,
};

/// The thread's period. XInput is read at each poll (`super::POLL`, 8 ms);
/// a snapshot is at most this much older than SDL's state when a poll
/// reads it.
const TICK: Duration = Duration::from_millis(1);
/// The period while no pad is open: only a pad that comes is looked for then,
/// and a player with a keyboard needs no thread that wakes a thousand times a
/// second. Adapted from a GPL-3.0-or-later port (docs/credits.md).
const IDLE_TICK: Duration = Duration::from_millis(16);
/// How long the hub's start waits for SDL to start before it gives up on it.
const START_WAIT: Duration = Duration::from_secs(10);
/// SDL runs a rumble for a duration; the title, as XInput, sets a speed
/// that holds until the next. A speed is sent for this long and sent again
/// after [`RUMBLE_RESEND`] (SDL then only moves its end), so it holds until
/// the title changes it, and ends by itself should this thread stop.
const RUMBLE_HOLD_MS: u32 = 2000;
const RUMBLE_RESEND: Duration = Duration::from_secs(1);
/// A DualSense's adaptive-trigger effect is sent again this long after it
/// was last sent while one holds, should anything else have written the
/// pad's triggers since.
const TRIGGERS_RESEND: Duration = Duration::from_secs(2);
/// How long [`release`] waits for the thread to release the pads at exit,
/// as the HID readers' release (`super::playstation`).
const RELEASE_WAIT: Duration = Duration::from_millis(250);
/// SDL hands a pad's output reports to a thread of its own that writes
/// them: the release is given this long to reach the pads before
/// [`release`] is told it went.
const RELEASE_FLUSH: Duration = Duration::from_millis(50);

/// The SDL thread runs: [`release`] has someone to ask.
static RUNNING: AtomicBool = AtomicBool::new(false);
/// [`release`] asked the thread to release the pads.
static RELEASE_ASKED: AtomicBool = AtomicBool::new(false);
/// The thread released them (`true`), and the wake-up of [`release`].
static RELEASED: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
/// A trigger at least this far down (of 32767) counts as down in the edge
/// lines: half way, as XInput's 128 of 255.
const TRIGGER_DOWN: i16 = 16384;

const SDL_INIT_GAMEPAD: u32 = 0x2000;

/// `SDL_GamepadButton` by position (south: Xbox A, PlayStation cross), and
/// our bit for it. Touchpad click (20) maps to `VIEW` alongside Back (4),
/// matching native PlayStation HID (`super::playstation`). Not given to the
/// title: guide, paddles, misc.
const BUTTONS: [(c_int, u32); 15] = [
    (0, A), // south
    (1, B), // east
    (2, X), // west
    (3, Y), // north
    (4, VIEW),
    (6, MENU), // start
    (7, LEFT_STICK),
    (8, RIGHT_STICK),
    (9, LEFT_SHOULDER),
    (10, RIGHT_SHOULDER),
    (11, UP),
    (12, DOWN),
    (13, LEFT),
    (14, RIGHT),
    (20, VIEW), // touchpad click
];
/// `SDL_GamepadAxis`: left x and y, right x and y, left and right trigger.
const AXES: usize = 6;

/// SDL's hints for a process that is not SDL's app, set before it starts
/// (`SDL_hints.h`).
const HINTS: [(&CStr, &CStr); 3] = [
    // SDL would set the system timer to 1 ms for the process: the title's
    // timing would then differ with SDL3.dll there or not.
    (c"SDL_TIMER_RESOLUTION", c"0"),
    // SDL would turn SIGINT and SIGTERM into a quit event nobody here reads
    // (documented for POSIX; set wherever).
    (c"SDL_NO_SIGNAL_HANDLERS", c"1"),
    // The pads are read whatever window has focus, as XInput reads them;
    // focus is the layer's to judge (the keyboard's).
    (c"SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", c"1"),
];

type Gamepad = *mut c_void;
type Export = unsafe extern "system" fn() -> isize;

/// The SDL functions used, with their signatures from SDL 3.4's headers.
macro_rules! api {
    ($($field:ident: $name:literal => $ty:ty,)*) => {
        struct Api {
            $($field: $ty,)*
        }

        impl Api {
            fn bind(find: impl Fn(&CStr) -> Result<Export, String>) -> Result<Api, String> {
                Ok(Api {
                    $($field: {
                        let f = find($name)?;
                        // SAFETY: SDL's export of that name, of that signature.
                        unsafe { std::mem::transmute::<Export, $ty>(f) }
                    },)*
                })
            }
        }
    };
}

api! {
    get_version: c"SDL_GetVersion" => unsafe extern "C" fn() -> c_int,
    set_main_ready: c"SDL_SetMainReady" => unsafe extern "C" fn(),
    set_hint: c"SDL_SetHint" => unsafe extern "C" fn(*const c_char, *const c_char) -> bool,
    init: c"SDL_Init" => unsafe extern "C" fn(u32) -> bool,
    quit: c"SDL_Quit" => unsafe extern "C" fn(),
    get_error: c"SDL_GetError" => unsafe extern "C" fn() -> *const c_char,
    free: c"SDL_free" => unsafe extern "C" fn(*mut c_void),
    set_joystick_events_enabled: c"SDL_SetJoystickEventsEnabled" => unsafe extern "C" fn(bool),
    set_gamepad_events_enabled: c"SDL_SetGamepadEventsEnabled" => unsafe extern "C" fn(bool),
    update_gamepads: c"SDL_UpdateGamepads" => unsafe extern "C" fn(),
    get_gamepads: c"SDL_GetGamepads" => unsafe extern "C" fn(*mut c_int) -> *mut u32,
    open_gamepad: c"SDL_OpenGamepad" => unsafe extern "C" fn(u32) -> Gamepad,
    close_gamepad: c"SDL_CloseGamepad" => unsafe extern "C" fn(Gamepad),
    gamepad_connected: c"SDL_GamepadConnected" => unsafe extern "C" fn(Gamepad) -> bool,
    get_gamepad_name: c"SDL_GetGamepadName" => unsafe extern "C" fn(Gamepad) -> *const c_char,
    get_gamepad_button: c"SDL_GetGamepadButton" => unsafe extern "C" fn(Gamepad, c_int) -> bool,
    get_gamepad_axis: c"SDL_GetGamepadAxis" => unsafe extern "C" fn(Gamepad, c_int) -> i16,
    rumble_gamepad: c"SDL_RumbleGamepad" => unsafe extern "C" fn(Gamepad, u16, u16, u32) -> bool,
    rumble_gamepad_triggers: c"SDL_RumbleGamepadTriggers" => unsafe extern "C" fn(Gamepad, u16, u16, u32) -> bool,
    get_gamepad_properties: c"SDL_GetGamepadProperties" => unsafe extern "C" fn(Gamepad) -> u32,
    get_boolean_property: c"SDL_GetBooleanProperty" => unsafe extern "C" fn(u32, *const c_char, bool) -> bool,
    get_gamepad_vendor: c"SDL_GetGamepadVendor" => unsafe extern "C" fn(Gamepad) -> u16,
    get_gamepad_product: c"SDL_GetGamepadProduct" => unsafe extern "C" fn(Gamepad) -> u16,
    send_gamepad_effect: c"SDL_SendGamepadEffect" => unsafe extern "C" fn(Gamepad, *const c_void, c_int) -> bool,
    set_gamepad_led: c"SDL_SetGamepadLED" => unsafe extern "C" fn(Gamepad, u8, u8, u8) -> bool,
}

impl Api {
    /// `SDL3.dll` from `LEONIDA_SDL_PATH`'s folder or the executable's, and its
    /// path.
    fn load() -> Result<(Api, PathBuf), String> {
        let folder = match std::env::var_os("LEONIDA_SDL_PATH").filter(|p| !p.is_empty()) {
            Some(folder) => PathBuf::from(folder),
            None => std::env::current_exe()
                .map_err(|e| format!("no SDL3.dll: the executable's folder is not known ({e})"))?
                .parent()
                .map(PathBuf::from)
                .unwrap_or_default(),
        };
        let path = folder.join("SDL3.dll");
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a terminated path.
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            return Err(format!(
                "SDL3.dll not loaded from {} ({}; LEONIDA_SDL_PATH names its folder)",
                path.display(),
                std::io::Error::last_os_error()
            ));
        }
        let api = Api::bind(|name| {
            // SAFETY: a loaded module and a terminated name.
            unsafe { GetProcAddress(module, name.as_ptr().cast()) }
                .ok_or_else(|| format!("{} has no {}", path.display(), name.to_string_lossy()))
        })?;
        Ok((api, path))
    }

    /// SDL's message for the last error on this thread.
    fn error(&self) -> String {
        // SAFETY: SDL's own string, valid until its next call on this thread.
        unsafe { text((self.get_error)()) }
    }

    /// The pads SDL lists now, in the order they connected; `None` when SDL
    /// fails to say.
    fn gamepads(&self) -> Option<Vec<u32>> {
        let mut count = 0;
        // SAFETY: room for the count.
        let list = unsafe { (self.get_gamepads)(&mut count) };
        if list.is_null() {
            return None;
        }
        // SAFETY: SDL's array of `count` ids, freed with SDL_free.
        let ids = unsafe { std::slice::from_raw_parts(list, count.max(0) as usize) }.to_vec();
        // SAFETY: as above.
        unsafe { (self.free)(list.cast()) };
        Some(ids)
    }
}

/// A C string of SDL's, or "" for none.
///
/// # Safety
/// `s` is null or a terminated string.
unsafe fn text(s: *const c_char) -> String {
    if s.is_null() {
        String::new()
    } else {
        // SAFETY: the caller's.
        unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()
    }
}

/// A slot's pad as the poll reads it.
#[derive(Clone, Copy)]
struct Snapshot {
    /// SDL's number for the pad: another pad in the slot has another.
    id: u32,
    state: PadState,
    /// What is down, in [`Packets`]' layout.
    down: u32,
    /// The changes of the slot's state the thread has seen.
    changes: u32,
    /// A DualSense or DualShock 4 ([`Sony`]).
    is_playstation: bool,
}

/// Between the thread and the source.
pub(super) struct Shared {
    pads: Mutex<[Option<Snapshot>; PADS]>,
    /// The motor speeds the title asked for last per slot (low, high) that
    /// the thread has not sent yet.
    rumble: Mutex<[Option<(u16, u16)>; PADS]>,
}

impl Shared {
    pub(super) fn source(self: &Arc<Self>) -> Box<dyn Source> {
        Box::new(Sdl { shared: self.clone(), packets: Packets::default(), ids: [None; PADS] })
    }

    pub(super) fn prompt_pad(&self) -> Option<super::LastInput> {
        use super::LastInput;
        let pads = lock(&self.pads);
        let mut kind = None;
        for pad in pads.iter().flatten() {
            if pad.is_playstation {
                return Some(LastInput::PlayStationPad);
            }
            kind = Some(LastInput::Pad);
        }
        kind
    }
}

/// The source: SDL's pads, the keyboard as with XInput.
pub(super) struct Sdl {
    shared: Arc<Shared>,
    packets: Packets,
    /// The pad last read in each slot.
    ids: [Option<u32>; PADS],
}

impl Source for Sdl {
    /// One turn of the thread can close a pad and open another in its slot,
    /// and no reading would see the slot empty: the new pad's stick, off its
    /// middle, would be a move of the old one. The first reading after that
    /// says that the pad there was is gone, as if it had come in time.
    /// (Adapted from a GPL-3.0-or-later port, native/NOTICE.md.)
    fn pad(&mut self, slot: usize) -> Option<PadState> {
        let there = lock(&self.shared.pads)[slot];
        let before = std::mem::replace(&mut self.ids[slot], there.map(|pad| pad.id));
        let Some(pad) = there.filter(|pad| before.is_none_or(|id| id == pad.id)) else {
            self.packets.gone(slot);
            return None;
        };
        self.packets.read(slot, pad.changes, pad.down, &pad.state);
        Some(pad.state)
    }

    fn pad_is_playstation(&self, slot: usize) -> bool {
        lock(&self.shared.pads)[slot].is_some_and(|pad| pad.is_playstation)
    }

    fn keys(&mut self) -> Vec<KeyState> {
        host::keys()
    }

    /// Leaves the speeds for the thread, which owns SDL.
    fn rumbler(&self) -> Rumbler {
        let shared = self.shared.clone();
        Box::new(move |slot, low, high| lock(&shared.rumble)[slot] = Some((low, high)))
    }
}

/// Starts SDL on a thread of its own and, once its gamepads run and the pads
/// there are open, what it shares with the source; why not, when it does not start.
pub(super) fn start() -> Result<Arc<Shared>, String> {
    let shared = Arc::new(Shared {
        pads: Mutex::new([None; PADS]),
        rumble: Mutex::new([None; PADS]),
    });
    // Unbuffered: a thread that starts after the wait gave up finds no one
    // to tell, and stops SDL.
    let (ready, started) = std::sync::mpsc::sync_channel(0);
    let theirs = shared.clone();
    std::thread::spawn(move || {
        leonida_tracy::thread_name("gameinput: sdl");
        run(ready, &theirs);
    });
    match started.recv_timeout(START_WAIT) {
        Ok(Ok(what)) => {
            tracing::info!("host pads: from {what}");
            Ok(shared)
        }
        Ok(Err(why)) => Err(why),
        Err(RecvTimeoutError::Timeout) => Err(format!(
            "SDL's gamepads did not start within {} s",
            START_WAIT.as_secs()
        )),
        Err(RecvTimeoutError::Disconnected) => Err("SDL's thread ended before SDL started".into()),
    }
}

/// SDL loaded, its hints set and its gamepads started.
fn sdl() -> Result<(Api, String), String> {
    let (api, path) = Api::load()?;
    // SAFETY: SDL's functions, called on the one thread that calls SDL, with
    // terminated strings.
    unsafe {
        // SDL_Init refuses a process whose entry point is not SDL's without it.
        (api.set_main_ready)();
        for (name, value) in HINTS {
            (api.set_hint)(name.as_ptr(), value.as_ptr());
        }
        if !(api.init)(SDL_INIT_GAMEPAD) {
            let why = api.error();
            (api.quit)();
            return Err(format!("SDL's gamepads did not start: {why}"));
        }
        // Nothing reads SDL's events here: the state is read from the pads.
        (api.set_joystick_events_enabled)(false);
        (api.set_gamepad_events_enabled)(false);
    }
    // SAFETY: as above.
    let version = unsafe { (api.get_version)() };
    let what = format!(
        "SDL {}.{}.{} ({})",
        version / 1_000_000,
        version / 1000 % 1000,
        version % 1000,
        path.display()
    );
    Ok((api, what))
}

/// The levels the title asked for last for the motors in each slot's triggers: the left's in the high half, the right's.
static TRIGGER_LEVELS: [AtomicU32; PADS] = [const { AtomicU32::new(0) }; PADS];

/// The title asks for `left` and `right` of the motors in the triggers of the pad in `slot`. They hold until the next, as the
/// body's do; the thread has them set where the pad has such motors (an Xbox One's or Series'). XInput drives none, and a
/// PlayStation pad's triggers are told apart (`super::playstation`).
pub(super) fn trigger_levels(slot: usize, left: u16, right: u16) {
    if let Some(levels) = TRIGGER_LEVELS.get(slot) {
        levels.store(u32::from(left) << 16 | u32::from(right), Ordering::Relaxed);
    }
}

/// `SDL_PROP_GAMEPAD_CAP_TRIGGER_RUMBLE_BOOLEAN`.
const CAP_TRIGGER_RUMBLE: &CStr = c"SDL.joystick.cap.trigger_rumble";

/// The motors in a pad's triggers: the levels that run, and when they were last sent; none while they stand still.
#[derive(Default)]
struct TriggerMotors(Option<((u16, u16), Instant)>);

impl TriggerMotors {
    /// What is to be sent for the levels `wanted` at `now`: a change, or once more what runs; `(0, 0)` stops them.
    fn send(&mut self, wanted: (u16, u16), now: Instant) -> Option<(u16, u16)> {
        let due = match self.0 {
            None => wanted != (0, 0),
            Some((running, sent)) => running != wanted || now.duration_since(sent) >= RUMBLE_RESEND,
        };
        if due {
            self.0 = (wanted != (0, 0)).then_some((wanted, now));
        }
        due.then_some(wanted)
    }
}

/// A pad SDL opened, in a slot.
struct Pad {
    id: u32,
    gamepad: Gamepad,
    name: String,
    raw: Raw,
    /// The speeds being held, and when they were last sent.
    rumble: Option<((u16, u16), Instant)>,
    /// The motors in its triggers; `None` for a pad without.
    trigger_motors: Option<TriggerMotors>,
    /// A PlayStation pad (`super::playstation::Sony`), by its vendor and
    /// product ids.
    sony: Option<Sony>,
    /// The adaptive-trigger effects sent to it last (a DualSense), and when.
    triggers: (Triggers, Option<Instant>),
    /// The light bar colour sent to it last (a PlayStation pad); `None`
    /// while it shows SDL's own.
    lightbar: Option<[u8; 3]>,
}

/// A pad's state as SDL gives it: our button bits, the axes.
#[derive(Clone, Copy, Default, PartialEq)]
struct Raw {
    buttons: u32,
    axes: [i16; AXES],
}

fn buttons_from(mut pressed: impl FnMut(c_int) -> bool) -> u32 {
    BUTTONS
        .iter()
        .filter(|&&(button, _)| pressed(button))
        .fold(0, |all, (_, bit)| all | bit)
}

impl Raw {
    fn read(api: &Api, gamepad: Gamepad) -> Raw {
        // SAFETY: an open gamepad and SDL's button and axis numbers.
        unsafe {
            Raw {
                buttons: buttons_from(|button| (api.get_gamepad_button)(gamepad, button)),
                axes: std::array::from_fn(|axis| (api.get_gamepad_axis)(gamepad, axis as c_int)),
            }
        }
    }

    /// Raw values, no dead zone, as XInput's (`host::convert`): sticks -1
    /// to 1 with up positive (SDL's y is positive down), triggers 0 to 1.
    fn state(&self) -> PadState {
        let [
            left_x,
            left_y,
            right_x,
            right_y,
            left_trigger,
            right_trigger,
        ] = self.axes.map(f32::from);
        let stick = |v: f32| (v / 32767.0).clamp(-1.0, 1.0);
        let trigger = |v: f32| (v / 32767.0).clamp(0.0, 1.0);
        PadState {
            buttons: self.buttons,
            left_trigger: trigger(left_trigger),
            right_trigger: trigger(right_trigger),
            left_x: stick(left_x),
            left_y: stick(-left_y),
            right_x: stick(right_x),
            right_y: stick(-right_y),
        }
    }

    /// What is down, in [`Packets`]' layout: XInput's button bits, the
    /// triggers past half way above them.
    fn down(&self) -> u32 {
        u32::from(host::xinput_buttons(self.buttons))
            | u32::from(self.axes[4] >= TRIGGER_DOWN) << 16
            | u32::from(self.axes[5] >= TRIGGER_DOWN) << 17
    }
}

/// What the thread keeps across ticks.
struct Thread<'a> {
    api: Api,
    shared: &'a Shared,
    pads: [Option<Pad>; PADS],
    /// Per slot, the changes of its state seen, a pad coming counting as
    /// one: it only rises, whichever pad is in the slot.
    changes: [u32; PADS],
    /// Pads SDL did not open, not tried again while it lists them.
    refused: Vec<u32>,
    /// SDL refused a rumble (said once).
    rumble_refused: bool,
    /// SDL refused one of the triggers' motors (said once).
    trigger_rumble_refused: bool,
    /// SDL refused a trigger effect (said once).
    effect_refused: bool,
    /// SDL refused a light bar colour (said once).
    led_refused: bool,
    /// The pads were released for the exit: nothing more is sent to them.
    released: bool,
}

/// The thread's period with these pads open.
fn period<T>(pads: &[Option<T>]) -> Duration {
    if pads.iter().any(Option::is_some) { TICK } else { IDLE_TICK }
}

/// The thread that owns SDL: starts it, tells `ready` how it went, then
/// ticks for as long as the process runs.
fn run(ready: SyncSender<Result<String, String>>, shared: &Shared) {
    let (api, what) = match sdl() {
        Ok(started) => started,
        Err(why) => {
            let _ = ready.send(Err(why));
            return;
        }
    };
    let mut thread = Thread {
        api,
        shared,
        pads: [const { None }; PADS],
        changes: [0; PADS],
        refused: Vec::new(),
        rumble_refused: false,
        trigger_rumble_refused: false,
        effect_refused: false,
        led_refused: false,
        released: false,
    };
    // The first poll sees the pads there are.
    thread.tick();
    if ready.send(Ok(what)).is_err() {
        thread.stop();
        return;
    }
    RUNNING.store(true, Ordering::Release);
    loop {
        std::thread::sleep(period(&thread.pads));
        thread.tick();
    }
}

/// At exit: has the SDL thread stop the motors of the pads it opened and
/// release a DualSense's adaptive triggers (a pad keeps the last effect it
/// was sent after the process ends), and waits up to [`RELEASE_WAIT`] for
/// it. `false` when SDL does not run or the thread did not answer in time.
/// Safe to call more than once and from any thread but SDL's.
pub(super) fn release() -> bool {
    if !RUNNING.load(Ordering::Acquire) {
        return false;
    }
    RELEASE_ASKED.store(true, Ordering::Release);
    let (done, wake) = &RELEASED;
    let done = done.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (done, _) = wake
        .wait_timeout_while(done, RELEASE_WAIT, |done| !*done)
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *done
}

impl Thread<'_> {
    fn tick(&mut self) {
        pump();
        // SAFETY: SDL's call, on its thread.
        unsafe { (self.api.update_gamepads)() };
        self.plug();
        self.read();
        if self.released {
            return;
        }
        if RELEASE_ASKED.load(Ordering::Acquire) {
            self.release();
            return;
        }
        self.rumble();
        self.trigger_motors();
        self.triggers();
        self.lightbar();
    }

    /// Stops every open pad's motors and releases a DualSense's triggers
    /// (`0x05` on both), then tells [`release`] and sends nothing more.
    fn release(&mut self) {
        self.released = true;
        let off = Triggers {
            left: playstation::effect_off(),
            right: playstation::effect_off(),
        };
        let mut any = false;
        for pad in self.pads.iter_mut().flatten() {
            any = true;
            // SAFETY: an open gamepad.
            unsafe { (self.api.rumble_gamepad)(pad.gamepad, 0, 0, 0) };
            pad.rumble = None;
            if let Some(TriggerMotors(Some(_))) = pad.trigger_motors.take() {
                // SAFETY: an open gamepad.
                unsafe { (self.api.rumble_gamepad_triggers)(pad.gamepad, 0, 0, 0) };
            }
            if pad.sony == Some(Sony::DualSense)
                && let Some(block) = playstation::trigger_effect_block(off)
            {
                // SAFETY: an open gamepad and `block.len()` bytes.
                unsafe {
                    (self.api.send_gamepad_effect)(pad.gamepad, block.as_ptr().cast(), block.len() as c_int)
                };
                pad.triggers = (off, Some(Instant::now()));
            }
            // The colour the PS5 build puts back, as the HID readers do
            // when they changed it.
            if pad.lightbar.take().is_some() {
                let [red, green, blue] = playstation::LIGHTBAR_DEFAULT;
                // SAFETY: an open gamepad.
                unsafe { (self.api.set_gamepad_led)(pad.gamepad, red, green, blue) };
            }
        }
        if any {
            std::thread::sleep(RELEASE_FLUSH);
            tracing::info!("host pads: released for the exit (motors stopped, DualSense triggers released)");
        }
        let (done, wake) = &RELEASED;
        *done.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        wake.notify_all();
    }

    /// Closes the pads that went, opens those that came.
    fn plug(&mut self) {
        let Some(listed) = self.api.gamepads() else {
            return;
        };
        for slot in 0..PADS {
            let Some(pad) = &self.pads[slot] else {
                continue;
            };
            // SAFETY: an open gamepad.
            if listed.contains(&pad.id) && unsafe { (self.api.gamepad_connected)(pad.gamepad) } {
                continue;
            }
            tracing::info!(slot, "host pads: disconnected: {}", pad.name);
            let sony = pad.sony.is_some();
            // SAFETY: an open gamepad, closed once.
            unsafe { (self.api.close_gamepad)(pad.gamepad) };
            self.pads[slot] = None;
            lock(&self.shared.pads)[slot] = None;
            if sony && !self.pads.iter().flatten().any(|p| p.sony.is_some()) {
                playstation::sdl_connected(false);
            }
        }
        self.refused.retain(|id| listed.contains(id));
        for id in listed {
            if self.refused.contains(&id) || self.pads.iter().flatten().any(|p| p.id == id) {
                continue;
            }
            let Some(slot) = self.pads.iter().position(Option::is_none) else {
                return;
            };
            // SAFETY: an id SDL listed.
            let gamepad = unsafe { (self.api.open_gamepad)(id) };
            if gamepad.is_null() {
                tracing::warn!(
                    id,
                    "host pads: SDL did not open a pad, it is left out: {}",
                    self.api.error()
                );
                self.refused.push(id);
                continue;
            }
            // SAFETY: an open gamepad; its name or null.
            let name = unsafe { text((self.api.get_gamepad_name)(gamepad)) };
            let raw = Raw::read(&self.api, gamepad);
            // SAFETY: an open gamepad.
            let sony = unsafe {
                Sony::of((self.api.get_gamepad_vendor)(gamepad), (self.api.get_gamepad_product)(gamepad))
            };
            if sony.is_some() {
                playstation::sdl_connected(true);
            }
            // SAFETY: an open gamepad and a terminated name; the default for a pad SDL has no properties of.
            let trigger_motors = sony.is_none()
                && unsafe {
                    (self.api.get_boolean_property)((self.api.get_gamepad_properties)(gamepad), CAP_TRIGGER_RUMBLE.as_ptr(), false)
                };
            tracing::info!(slot, trigger_motors, "host pads: connected: {name}");
            // (What was asked of the slot was for the pad before.)
            trigger_levels(slot, 0, 0);
            self.pads[slot] = Some(Pad {
                id,
                gamepad,
                name,
                raw,
                rumble: None,
                trigger_motors: trigger_motors.then(TriggerMotors::default),
                sony,
                // Not a sent effect: the first send releases what a former
                // session left on the triggers.
                triggers: (Triggers { left: [0xFF; 11], right: [0xFF; 11] }, None),
                lightbar: None,
            });
            self.changes[slot] = self.changes[slot].wrapping_add(1);
            lock(&self.shared.pads)[slot] = Some(Snapshot {
                id,
                state: raw.state(),
                down: raw.down(),
                changes: self.changes[slot],
                is_playstation: sony.is_some(),
            });
        }
    }

    /// The open pads' states into the snapshot.
    fn read(&mut self) {
        let mut changed = [None; PADS];
        for (slot, pad) in self.pads.iter_mut().enumerate() {
            let Some(pad) = pad else {
                continue;
            };
            let raw = Raw::read(&self.api, pad.gamepad);
            if raw != pad.raw {
                pad.raw = raw;
                self.changes[slot] = self.changes[slot].wrapping_add(1);
                changed[slot] = Some(Snapshot {
                    id: pad.id,
                    state: raw.state(),
                    down: raw.down(),
                    changes: self.changes[slot],
                    is_playstation: pad.sony.is_some(),
                });
            }
        }
        if changed.iter().any(Option::is_some) {
            let mut snapshot = lock(&self.shared.pads);
            for (slot, pad) in changed.into_iter().enumerate() {
                if pad.is_some() {
                    snapshot[slot] = pad;
                }
            }
        }
    }

    /// Sends the speeds the title asked for, and again those held (a request
    /// for an empty slot is dropped, as XInput's fails); 0, 0 stops.
    fn rumble(&mut self) {
        let asked = std::mem::take(&mut *lock(&self.shared.rumble));
        for (slot, pad) in self.pads.iter_mut().enumerate() {
            let Some(pad) = pad else {
                continue;
            };
            let held = pad
                .rumble
                .filter(|(_, sent)| sent.elapsed() >= RUMBLE_RESEND)
                .map(|(speeds, _)| speeds);
            let Some(speeds @ (low, high)) = asked[slot].or(held) else {
                continue;
            };
            let stop = speeds == (0, 0);
            // SAFETY: an open gamepad.
            let sent = unsafe {
                (self.api.rumble_gamepad)(
                    pad.gamepad,
                    low,
                    high,
                    if stop { 0 } else { RUMBLE_HOLD_MS },
                )
            };
            if !sent && !self.rumble_refused {
                self.rumble_refused = true;
                tracing::warn!(
                    slot,
                    "host pads: SDL refused a rumble, the pad stays still: {}",
                    self.api.error()
                );
            }
            pad.rumble = (!stop).then(|| (speeds, Instant::now()));
        }
    }

    /// The motors in the triggers of the pads that have them, at the levels the title asked for; still while the player uses
    /// the keyboard, as the body's.
    fn trigger_motors(&mut self) {
        let mut still = None;
        for (pad, levels) in self.pads.iter_mut().zip(&TRIGGER_LEVELS) {
            let Some((pad, motors)) = pad.as_mut().and_then(|pad| Some((pad.gamepad, pad.trigger_motors.as_mut()?))) else {
                continue;
            };
            let mut wanted = levels.load(Ordering::Relaxed);
            if wanted != 0 && *still.get_or_insert_with(super::keyboard_in_use) {
                wanted = 0;
            }
            let Some((left, right)) = motors.send(((wanted >> 16) as u16, wanted as u16), Instant::now()) else {
                continue;
            };
            let hold = if (left, right) == (0, 0) { 0 } else { RUMBLE_HOLD_MS };
            // SAFETY: an open gamepad.
            let sent = unsafe { (self.api.rumble_gamepad_triggers)(pad, left, right, hold) };
            if !sent && !self.trigger_rumble_refused {
                self.trigger_rumble_refused = true;
                tracing::warn!("host pads: SDL refused a rumble of the triggers: {}", self.api.error());
            }
        }
    }

    /// The title's adaptive-trigger effects to the DualSenses SDL opened:
    /// with SDL reading the pads, no HID reader of ours writes them
    /// (`super::playstation`). Sent when they change, and again every
    /// [`TRIGGERS_RESEND`] while one holds; a trigger whose effect ended is
    /// released.
    fn triggers(&mut self) {
        let wanted = playstation::triggers();
        for pad in self.pads.iter_mut().flatten() {
            if pad.sony != Some(Sony::DualSense) {
                continue;
            }
            let (sent, at) = pad.triggers;
            let due = wanted != Triggers::default()
                && at.is_none_or(|at| at.elapsed() >= TRIGGERS_RESEND);
            if wanted == sent && !due {
                continue;
            }
            pad.triggers = (wanted, Some(Instant::now()));
            let Some(block) =
                playstation::trigger_effect_block(playstation::resolve_trigger_transition(sent, wanted))
            else {
                continue;
            };
            // SAFETY: an open gamepad and `block.len()` bytes.
            let done = unsafe {
                (self.api.send_gamepad_effect)(pad.gamepad, block.as_ptr().cast(), block.len() as c_int)
            };
            if !done && !self.effect_refused {
                self.effect_refused = true;
                tracing::warn!(
                    "host pads: SDL refused a DualSense trigger effect, the triggers stay as they are: {}",
                    self.api.error()
                );
            }
        }
    }

    /// The light bar colour to the PlayStation pads SDL opened: the title's
    /// own (police lights, the like), or the one `LEONIDA_DS_LIGHTBAR` or
    /// F1 sets ([`playstation::lightbar`]), as the HID readers send it,
    /// when it changes. With none, SDL's own colour stays.
    fn lightbar(&mut self) {
        let wanted = playstation::lightbar();
        for pad in self.pads.iter_mut().flatten() {
            let Some(colour @ [red, green, blue]) = lightbar_due(pad.sony, pad.lightbar, wanted) else {
                continue;
            };
            pad.lightbar = Some(colour);
            // SAFETY: an open gamepad.
            let done = unsafe { (self.api.set_gamepad_led)(pad.gamepad, red, green, blue) };
            if !done && !self.led_refused {
                self.led_refused = true;
                tracing::warn!(
                    "host pads: SDL refused a light bar colour, the light bar stays as it is: {}",
                    self.api.error()
                );
            }
        }
    }

    /// Closes the pads and stops SDL.
    fn stop(&mut self) {
        for pad in self.pads.iter_mut().filter_map(Option::take) {
            // SAFETY: an open gamepad, closed once.
            unsafe { (self.api.close_gamepad)(pad.gamepad) };
        }
        // SAFETY: SDL's call, on the thread that started it.
        unsafe { (self.api.quit)() };
    }
}

/// The colour to send a pad that was sent `sent` last: `wanted` when it is
/// a PlayStation pad and the colour is new to it. A `wanted` of `None`
/// sends nothing: the pad keeps the colour it shows.
fn lightbar_due(sony: Option<Sony>, sent: Option<[u8; 3]>, wanted: Option<[u8; 3]>) -> Option<[u8; 3]> {
    sony?;
    wanted.filter(|_| wanted != sent)
}

/// The messages of this thread's windows: any window SDL made on it gets
/// them here, as an app's event loop would give them.
fn pump() {
    // SAFETY: room for a message; a message taken is handed on as is.
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_with_a_pad_open_is_sdl_asked_every_millisecond() {
        let mut pads = [None; PADS];
        assert_eq!(period(&pads), IDLE_TICK);
        for slot in 0..PADS {
            pads[slot] = Some(());
            assert_eq!(period(&pads), TICK, "a pad in slot {slot}");
            pads[slot] = None;
        }
        assert_eq!(period(&pads), IDLE_TICK, "they all went");
    }

    #[test]
    fn light_bar_goes_to_playstation_pads_when_it_changes() {
        let (red, blue) = ([0xFF, 0, 0], [0, 0, 0xFF]);
        let ds = Some(Sony::DualSense);
        assert_eq!(lightbar_due(ds, None, Some(red)), Some(red));
        assert_eq!(lightbar_due(ds, Some(red), Some(red)), None);
        assert_eq!(lightbar_due(ds, Some(red), Some(blue)), Some(blue));
        assert_eq!(lightbar_due(Some(Sony::DualShock4), None, Some(blue)), Some(blue));
        // No colour asked: SDL's own stays.
        assert_eq!(lightbar_due(ds, None, None), None);
        assert_eq!(lightbar_due(ds, Some(red), None), None);
        // Not a PlayStation pad: nothing.
        assert_eq!(lightbar_due(None, None, Some(red)), None);
    }

    #[test]
    fn release_waits_for_the_thread_and_gives_up_without_it() {
        // Run in an isolated child process: the release state is global.
        const CHILD: &str = "LEONIDA_TEST_SDL_RELEASE";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed;"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        // No SDL thread: nothing asked, no wait.
        let start = Instant::now();
        assert!(!release());
        assert!(!RELEASE_ASKED.load(Ordering::Acquire));
        assert!(start.elapsed() < RELEASE_WAIT);

        // A thread that does not answer: given up after the wait.
        RUNNING.store(true, Ordering::Release);
        let start = Instant::now();
        assert!(!release());
        assert!(start.elapsed() >= RELEASE_WAIT);
        assert!(RELEASE_ASKED.load(Ordering::Acquire));

        // A thread that answers, as `Thread::release` does.
        let answer = std::thread::spawn(|| {
            while !RELEASE_ASKED.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(1));
            }
            std::thread::sleep(Duration::from_millis(20));
            let (done, wake) = &RELEASED;
            *done.lock().unwrap() = true;
            wake.notify_all();
        });
        assert!(release());
        answer.join().unwrap();
        // Released already: a second call does not wait.
        let start = Instant::now();
        assert!(release());
        assert!(start.elapsed() < RELEASE_WAIT);
    }

    #[test]
    fn touchpad_click_and_back_both_map_to_view() {
        const SDL_GAMEPAD_BUTTON_BACK: c_int = 4;
        const SDL_GAMEPAD_BUTTON_TOUCHPAD: c_int = 20;

        assert_eq!(buttons_from(|b| b == SDL_GAMEPAD_BUTTON_TOUCHPAD), VIEW);
        assert_eq!(buttons_from(|b| b == SDL_GAMEPAD_BUTTON_BACK), VIEW);
        assert_eq!(
            buttons_from(|b| b == SDL_GAMEPAD_BUTTON_TOUCHPAD || b == SDL_GAMEPAD_BUTTON_BACK),
            VIEW
        );

        let raw = Raw {
            buttons: buttons_from(|b| b == SDL_GAMEPAD_BUTTON_TOUCHPAD),
            axes: [0; AXES],
        };
        assert_eq!(raw.state().buttons, VIEW);
        // XINPUT_GAMEPAD_BACK (0x0020) is reflected in edge-line `down()`.
        assert_eq!(raw.down(), 0x0020);
    }

    /// Levels are sent as they change and once more while they hold; a stop is sent once.
    #[test]
    fn the_triggers_motors_are_sent_what_changes_and_what_holds() {
        let mut motors = TriggerMotors::default();
        let start = Instant::now();
        assert_eq!(motors.send((0, 0), start), None, "still already");
        assert_eq!(motors.send((5, 9), start), Some((5, 9)));
        assert_eq!(motors.send((5, 9), start + RUMBLE_RESEND / 2), None);
        assert_eq!(motors.send((5, 9), start + RUMBLE_RESEND), Some((5, 9)), "before the hold ends");
        assert_eq!(motors.send((0, 9), start + RUMBLE_RESEND), Some((0, 9)));
        assert_eq!(motors.send((0, 0), start + RUMBLE_RESEND), Some((0, 0)));
        assert_eq!(motors.send((0, 0), start + RUMBLE_RESEND * 5), None);
        const { assert!(RUMBLE_RESEND.as_millis() < RUMBLE_HOLD_MS as u128) };
    }

    #[test]
    fn unmapped_sdl_buttons_do_not_leak_bits() {
        // Guide (5), Misc1 (15), Paddles (16..=19), Misc2+ (21..=25).
        assert_eq!(buttons_from(|b| matches!(b, 5 | 15..=19 | 21..=25)), 0);
        assert_eq!(buttons_from(|b| b == 0 || b == 6 || b == 20), A | MENU | VIEW);
    }

    #[test]
    fn a_pad_in_the_place_of_another_starts_at_its_own_rest() {
        use super::super::grace::Grace;
        use super::super::{LastInput, PadMotion};
        let shared = Arc::new(Shared {
            pads: Mutex::new([None; PADS]),
            rumble: Mutex::new([None; PADS]),
        });
        let mut source = shared.source();
        let mut motion = PadMotion::default();
        let mut grace = Grace::new(Some(Duration::from_secs(1)));
        let now = Instant::now();
        let mut poll = |id, left_x| {
            let state = PadState { left_x, ..Default::default() };
            lock(&shared.pads)[1] = Some(Snapshot { id, state, down: 0, changes: 1, is_playstation: false });
            let pads: [_; PADS] = std::array::from_fn(|slot| source.pad(slot));
            let told = motion.activity(&pads, &[false; PADS]);
            (pads[1].map(|pad| pad.left_x), told, grace.poll(pads, now)[1].is_some())
        };
        assert_eq!(poll(10, 0.0), (Some(0.0), None, true));
        // Another pad, whose stick is worn: gone for one reading, and the title's device stays.
        assert_eq!(poll(11, 0.4), (None, None, true));
        assert_eq!(poll(11, 0.4), (Some(0.4), None, true));
        // Moved from there, it is in use.
        assert_eq!(poll(11, 0.9), (Some(0.9), Some(LastInput::Pad), true));
    }

    #[test]
    fn mapped_pads_are_visible_at_rest_and_follow_hotplug() {
        use super::super::LastInput;
        let shared = Arc::new(Shared {
            pads: Mutex::new([None; PADS]),
            rumble: Mutex::new([None; PADS]),
        });
        let idle = Snapshot { id: 1, state: PadState::default(), down: 0, changes: 1, is_playstation: false };
        assert_eq!(shared.prompt_pad(), None);
        lock(&shared.pads)[2] = Some(idle);
        assert_eq!(shared.prompt_pad(), Some(LastInput::Pad));
        let mut source = shared.source();
        let pad = source.pad(2).unwrap();
        assert!(!pad.pressed());
        lock(&shared.pads)[3] = Some(Snapshot { id: 2, is_playstation: true, ..idle });
        assert_eq!(shared.prompt_pad(), Some(LastInput::PlayStationPad));
        lock(&shared.pads)[3] = None;
        assert_eq!(shared.prompt_pad(), Some(LastInput::Pad));
        lock(&shared.pads)[2] = None;
        assert_eq!(shared.prompt_pad(), None);
        assert!(source.pad(2).is_none() && !source.pad_is_playstation(2));
    }
}
