//! What the player sees while something takes minutes before the game's own window is there (docs/PC_RENDER.md, "Pipelines before play"): what is being
//! done, how far it is, how long that takes, and a button to go on without waiting.
//!
//! It is a small window of its own, painted like a panel and with a thread of its own, so that it answers while the rest works. It stays until the
//! game's window is in front. If it went before that, Windows would hand the foreground to another program, and the game would begin behind that one.
use std::ptr::{null, null_mut};
use std::sync::atomic::Ordering::{Acquire, Release};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8};
use std::sync::mpsc::channel;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, ScreenToClient};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_RETURN, VK_SPACE};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::page::{ACCENT, CHOSEN, EDGE, How, LINE, Page, QUIET, Side, TEXT};
use super::paint::{Canvas, paint};

/// What the player wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Wish {
    Wait,
    /// To play now.
    GoOn,
    /// Not to play at all: the window was closed.
    End,
}

/// What stands in the window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Now {
    /// How far it is: all of it is one.
    part: f32,
    left: Option<Duration>,
    /// So many minutes the driver has been at the same one, if that is long.
    stands: Option<u64>,
    /// No game was asked for behind it.
    only_prepares: bool,
    /// It is over, and the game is starting.
    begins: bool,
}

/// What the pointer can be over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Spot {
    None,
    Button,
    Close,
}

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static WISH: AtomicU8 = AtomicU8::new(Wish::Wait as u8);
/// What stands there, and since when it says how long it takes.
static NOW: Mutex<(Now, Option<Instant>)> = Mutex::new((Now { part: 0.0, left: None, stands: None, only_prepares: false, begins: false }, None));
static OVER: AtomicU8 = AtomicU8::new(Spot::None as u8);
static DOWN: AtomicU8 = AtomicU8::new(Spot::None as u8);
/// It is to be painted anew, and has been told so.
static STALE: AtomicBool = AtomicBool::new(false);

/// Messages of ours: something in it is new; it is not needed any more.
const NEW: u32 = WM_APP + 1;
const GOES: u32 = WM_APP + 2;
/// Windows': the pointer went.
const WM_MOUSELEAVE: u32 = 0x02A3;

fn now() -> MutexGuard<'static, (Now, Option<Instant>)> {
    NOW.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---- What others say to it ---------------------------------------------------------------------------------------------------------------

/// Shows it. Whether it is there: without it all goes on the same, only nobody sees it. `only_prepares`: no game begins behind it.
pub(crate) fn open(only_prepares: bool) -> bool {
    *now() = (Now { only_prepares, ..Default::default() }, None);
    WISH.store(Wish::Wait as u8, Release);
    let (tell, there) = channel();
    let lives = move || {
        let window = make();
        let _ = tell.send(window.is_some());
        if window.is_some() {
            // SAFETY: messages for this thread's window, with room for one.
            unsafe {
                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
    };
    std::thread::Builder::new().name("pc-waiting".into()).spawn(lives).is_ok() && there.recv() == Ok(true)
}

/// This part of it is done (all is one), and the rest takes so long; or the driver has been at the same one for so long.
pub(crate) fn at(part: f32, left: Option<Duration>, stands: Option<Duration>) {
    /// (Or it would jump to and fro between two numbers.)
    const STAYS: Duration = Duration::from_secs(3);
    let mut n = now();
    let (was, since) = *n;
    let left = if was.left.is_none() || since.is_none_or(|s| s.elapsed() >= STAYS) { left } else { was.left };
    let is = Now { part: part.clamp(0.0, 1.0), left, stands: stands.map(|s| s.as_secs() / 60), ..was };
    if is != was {
        *n = (is, if left == was.left { since } else { Some(Instant::now()) });
        drop(n);
        anew();
    }
}

pub(crate) fn wish() -> Wish {
    match WISH.load(Acquire) {
        1 => Wish::GoOn,
        2 => Wish::End,
        _ => Wish::Wait,
    }
}

/// There is nothing to wait for any more but the game's own window.
pub(crate) fn begins() {
    now().0.begins = true;
    anew();
}

/// The game's window is in front.
pub(crate) fn over() {
    post(GOES);
}

fn post(message: u32) {
    let window = WINDOW.load(Acquire);
    if window != 0 {
        // SAFETY: a message with nothing in it, for a window of ours. (If that has gone, Windows says no.)
        unsafe { PostMessageW(window as HWND, message, 0, 0) };
    }
}

fn anew() {
    if !STALE.swap(true, Release) {
        post(NEW);
    }
}

// ---- What stands in it -------------------------------------------------------------------------------------------------------------------

/// Its size, in the height of its text; how far everything is from its edges; and where one can press.
const SIZE_OF: [f32; 2] = [36.0, 16.4];
const MARGIN: f32 = 2.2;
const BUTTON: [[f32; 2]; 2] = [[MARGIN, 12.2], [8.6, 2.5]];
const CLOSE: [[f32; 2]; 2] = [[SIZE_OF[0] - 3.4, 0.6], [2.8, 2.2]];

/// The height of its text on a screen that shows everything as large as it is.
const EM: f32 = 16.0;

fn page(now: &Now, over: Spot) -> Page {
    const ROOM: f32 = SIZE_OF[0] - 2.0 * MARGIN;
    let mut page = Page::wide(SIZE_OF[0]);
    page.more(SIZE_OF[1]);
    // (A window of its own, over whatever there is.)
    page.covers = 1.0;
    page.words([MARGIN, 1.0], [ROOM / 2.0, 1.4], "GRAND THEFT AUTO VI", How::of(ACCENT).em(0.8).bold());
    let mark = How::of(if over == Spot::Close { TEXT } else { QUIET }).em(1.4).at(Side::Middle);
    page.words(CLOSE[0], CLOSE[1], "\u{d7}", mark);
    page.words([MARGIN, 2.7], [ROOM, 2.4], "Preparing graphics programs", How::of(TEXT).em(1.6).bold());
    let why = match now.stands.filter(|_| !now.begins) {
        Some(_) => "Your graphics driver may need very long for one of them, up to 46 minutes. You need not wait: what is done is kept.",
        None => "This happens at the first start and after a new graphics driver. It keeps the game from stuttering while you play.",
    };
    page.words([MARGIN, 5.3], [ROOM, 2.9], why, How::of(QUIET).wrap());
    let part = if now.begins { 1.0 } else { now.part };
    page.fill([MARGIN, 8.8], [ROOM, 0.5], LINE);
    if part > 0.0 {
        page.fill([MARGIN, 8.8], [ROOM * part, 0.5], ACCENT);
    }
    if now.begins {
        let then = if now.only_prepares { "Ending\u{2026}" } else { "The game is starting\u{2026}" };
        page.words([MARGIN, 9.7], [ROOM, 1.5], then, How::of(TEXT).bold());
        return page;
    }
    page.words([MARGIN, 9.7], [ROOM / 2.0, 1.5], format!("{} %", (part * 100.0) as u32), How::of(TEXT).bold());
    page.words([MARGIN + ROOM / 2.0, 9.7], [ROOM / 2.0, 1.5], how_long(now), How::of(QUIET).at(Side::Right));
    page.fill(BUTTON[0], BUTTON[1], if over == Spot::Button { ACCENT } else { EDGE });
    let [[x, y], [w, h]] = BUTTON;
    if over != Spot::Button {
        page.fill([x + 0.07, y + 0.07], [w - 0.14, h - 0.14], CHOSEN);
    }
    // (What it stands at is made once more at the next start, and is the game's behind that.)
    let (go_on, then) = match now.only_prepares {
        false if now.stands.is_some() => ("Play now", "What is done is kept. The game makes what it needs of the rest, and may stutter."),
        true if now.stands.is_some() => ("Stop here", "What is done is kept."),
        false => ("Play now", "What is done is kept, the rest follows at the next start. The game may stutter until then."),
        true => ("Stop here", "What is done is kept. The rest is prepared at the next start."),
    };
    page.words([x, y], [w, h], go_on, How::of(TEXT).bold().at(Side::Middle));
    page.words([x + w + 1.2, y - 0.1], [ROOM - w - 1.2, h + 0.3], then, How::of(QUIET).em(0.88).wrap());
    page
}

fn how_long(now: &Now) -> String {
    if let Some(minutes) = now.stands {
        return format!("nothing finished for {minutes} minute{}", if minutes == 1 { "" } else { "s" });
    }
    match now.left.map(|l| l.as_secs()) {
        None => "working out how long it takes".into(),
        Some(0..60) => "less than a minute left".into(),
        Some(seconds) => {
            let minutes = seconds.div_ceil(60);
            format!("about {minutes} minute{} left", if minutes == 1 { "" } else { "s" })
        }
    }
}

/// What of it a place in the window belongs to.
fn spot(at: [f32; 2], em: f32, begins: bool) -> Spot {
    let on = |[[x, y], [w, h]]: [[f32; 2]; 2]| at[0] >= x * em && at[0] < (x + w) * em && at[1] >= y * em && at[1] < (y + h) * em;
    if on(CLOSE) {
        Spot::Close
    } else if on(BUTTON) && !begins {
        Spot::Button
    } else {
        Spot::None
    }
}

// ---- The window --------------------------------------------------------------------------------------------------------------------------

fn em(window: HWND) -> f32 {
    // SAFETY: a plain question.
    EM * unsafe { GetDpiForWindow(window) }.max(96) as f32 / 96.0
}

fn make() -> Option<HWND> {
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (class, name) = (wide("leonida-native-waiting"), wide("Grand Theft Auto VI"));
    // SAFETY: plain creations, with texts that have an end; the window belongs to this thread.
    unsafe {
        let module = GetModuleHandleW(null());
        let of = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(procedure),
            hInstance: module,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        // (It may be there from the last time.)
        RegisterClassExW(&of);
        let r = crate::system::window::first().2;
        let (more, style) = (WS_EX_LAYERED | WS_EX_APPWINDOW, WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX);
        // (How large everything is shown is the screen's: the window is there first, and then as large as that makes it.)
        let window = CreateWindowExW(more, class.as_ptr(), name.as_ptr(), style, r.left, r.top, 1, 1, null_mut(), null_mut(), module, null());
        if window.is_null() {
            return None;
        }
        let size = SIZE_OF.map(|n| (n * em(window)).ceil() as i32);
        let at = [(r.left + r.right - size[0]) / 2, (r.top + r.bottom - size[1]) / 2];
        SetWindowPos(window, null_mut(), at[0], at[1], 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        WINDOW.store(window as isize, Release);
        crate::system::iconed(window);
        show(window);
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
        Some(window)
    }
}

/// Paints it, and makes it as large as that is.
fn show(window: HWND) {
    STALE.store(false, Release);
    let is = now().0;
    let over = [Spot::None, Spot::Button, Spot::Close][usize::from(OVER.load(Acquire).min(2))];
    put(window, &page(&is, over), em(window));
}

/// Paints a page into a layered window of this thread.
fn put(window: HWND, page: &Page, em: f32) {
    let painted = paint(page, em);
    let there = painted.and_then(|(size, texels)| {
        let mut canvas = Canvas::new(size.map(|n| n as usize))?;
        canvas.texels().copy_from_slice(&texels);
        Ok((size, canvas))
    });
    let Ok((size, canvas)) = there else { return };
    let size = SIZE { cx: size[0] as i32, cy: size[1] as i32 };
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    // SAFETY: a window of this thread and a picture as large as is said.
    unsafe { UpdateLayeredWindow(window, null_mut(), null(), &size, canvas.dc(), &POINT { x: 0, y: 0 }, 0, &blend, ULW_ALPHA) };
}

/// The pointer is over something else.
fn over_is(window: HWND, spot: Spot) {
    if OVER.swap(spot as u8, Release) != spot as u8 {
        show(window);
    }
}

fn wants(what: Wish) {
    WISH.store(what as u8, Release);
}

extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    const STILL_DOWN: isize = 1 << 30;
    let place = |lparam: LPARAM| POINT { x: i32::from(lparam as i16), y: i32::from((lparam >> 16) as i16) };
    let on = |at: POINT| spot([at.x as f32, at.y as f32], em(window), now().0.begins);
    match message {
        NEW => show(window),
        // SAFETY: this thread's window.
        GOES => _ = unsafe { DestroyWindow(window) },
        WM_DESTROY => {
            WINDOW.store(0, Release);
            // SAFETY: a plain call: this thread is done.
            unsafe { PostQuitMessage(0) };
        }
        WM_CLOSE => {
            wants(Wish::End);
            // (What is begun comes to its end first; nobody has to look at that.)
            // SAFETY: this thread's window.
            unsafe { ShowWindow(window, SW_HIDE) };
        }
        // Everywhere but where one can press it is held like by its title.
        WM_NCHITTEST => {
            let mut at = place(lparam);
            // SAFETY: a plain conversion.
            unsafe { ScreenToClient(window, &mut at) };
            return if on(at) == Spot::None { HTCAPTION } else { HTCLIENT } as LRESULT;
        }
        WM_MOUSEMOVE => {
            let mut leaves = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: window, dwHoverTime: 0 };
            // SAFETY: a plain request.
            unsafe { TrackMouseEvent(&mut leaves) };
            over_is(window, on(place(lparam)));
        }
        WM_MOUSELEAVE => over_is(window, Spot::None),
        WM_LBUTTONDOWN => DOWN.store(on(place(lparam)) as u8, Release),
        WM_LBUTTONUP => {
            let was = DOWN.swap(Spot::None as u8, Release);
            match on(place(lparam)) {
                Spot::Button if was == Spot::Button as u8 => wants(Wish::GoOn),
                // SAFETY: a message for this thread's window.
                Spot::Close if was == Spot::Close as u8 => _ = unsafe { PostMessageW(window, WM_CLOSE, 0, 0) },
                _ => {}
            }
        }
        WM_KEYDOWN if lparam & STILL_DOWN == 0 && [VK_RETURN, VK_SPACE].contains(&(wparam as u16)) && !now().0.begins => wants(Wish::GoOn),
        WM_DPICHANGED if lparam != 0 => {
            // SAFETY: Windows sends the place it proposes along.
            let r = unsafe { *(lparam as *const RECT) };
            // SAFETY: this thread's window.
            unsafe { SetWindowPos(window, null_mut(), r.left, r.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
            show(window);
        }
        // SAFETY: as Windows gave them.
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_how_far_it_is_and_how_long_it_takes() {
        let is = Now { part: 0.439, left: Some(Duration::from_secs(341)), ..Default::default() };
        let text = page(&is, Spot::None).text().join("|");
        for part in ["43 %", "about 6 minutes left", "Play now"] {
            assert!(text.contains(part), "{part}: {text}");
        }
        let long = |s| how_long(&Now { left: Some(Duration::from_secs(s)), ..is });
        assert_eq!([long(0), long(59), long(60), long(61)], ["less than a minute left", "less than a minute left", "about 1 minute left", "about 2 minutes left"]);
        // Nothing to press when the game starts, and everything is done.
        let text = page(&Now { begins: true, ..is }, Spot::None).text().join("|");
        assert!(text.contains("is starting") && !text.contains("Play now") && !text.contains('%'), "{text}");
        assert!(page(&Now::default(), Spot::None).text().contains(&"0 %"));
    }

    /// The driver may be at one for an hour. Then no time that is left stands there, which nobody knows, but that it goes on, and that one need not wait.
    #[test]
    fn it_says_that_it_goes_on_while_one_takes_very_long() {
        let is = Now { part: 0.998, left: Some(Duration::from_secs(20)), stands: Some(12), ..Default::default() };
        let text = page(&is, Spot::None).text().join("|");
        for part in ["99 %", "very long", "46 minutes", "need not wait", "what is done is kept", "nothing finished for 12 minutes", "Play now"] {
            assert!(text.contains(part), "{part}: {text}");
        }
        // (It may be the game that makes those in the end. And it need not be the driver: the card may have been lost, or memory be short.)
        assert!(!text.contains("at the next start") && text.contains("may need"), "{text}");
        assert!(!text.contains("left"), "{text}");
        // What is done is kept, and that is said beside the button all the time.
        let text = page(&Now { stands: None, ..is }, Spot::None).text().join("|");
        assert!(text.contains("Play now") && text.contains("What is done is kept"), "{text}");
        // Where no game was asked for, nobody is told that one begins.
        for stands in [None, Some(12)] {
            let text = page(&Now { stands, only_prepares: true, ..is }, Spot::None).text().join("|");
            assert!(text.contains("Stop here") && text.contains("kept") && !text.contains("Play now") && !text.contains("stutter where"), "{text}");
        }
        let text = page(&Now { begins: true, only_prepares: true, ..is }, Spot::None).text().join("|");
        assert!(!text.contains("starting") && !text.contains("very long"), "{text}");
    }

    #[test]
    fn one_can_press_the_button_and_the_cross() {
        let at = |x: f32, y: f32| spot([x * 20.0, y * 20.0], 20.0, false);
        assert_eq!((at(5.0, 13.0), at(5.0, 11.0), at(34.0, 1.5), at(20.0, 3.0)), (Spot::Button, Spot::None, Spot::Close, Spot::None));
        assert_eq!(spot([100.0, 260.0], 20.0, true), Spot::None);
    }

    /// The window itself, as Windows has it: what is pressed on it is heard, and it goes when it is told to. (With `LEONIDA_NATIVE_TEST_PICTURE` it is
    /// written into that file, to be looked at.)
    #[test]
    fn the_window_hears_what_is_pressed_and_goes_when_it_is_told_to() {
        if !crate::d3d::tests::may_use_the_card() {
            return;
        }
        assert!(open(false));
        let window = WINDOW.load(Acquire) as HWND;
        assert!(!window.is_null() && wish() == Wish::Wait);
        at(0.43, Some(Duration::from_secs(341)), None);
        let em = em(window);
        let middle = |[[x, y], [w, h]]: [[f32; 2]; 2]| (((y + h / 2.0) * em) as isize) << 16 | ((x + w / 2.0) * em) as isize;
        // SAFETY: messages for a window of this process; they are answered before this goes on.
        let send = |message, wparam, lparam| unsafe { SendMessageW(window, message, wparam, lparam) };
        if let Ok(path) = std::env::var("LEONIDA_NATIVE_TEST_PICTURE") {
            let ([w, h], texels) = paint(&page(&now().0, Spot::Button), em).unwrap();
            let rgb: Vec<u8> = texels.iter().flat_map(|t| [(t >> 16) as u8, (t >> 8) as u8, *t as u8]).collect();
            std::fs::write(path, [format!("P6 {w} {h} 255\n").as_bytes(), &rgb].concat()).unwrap();
        }
        // Pressed beside the button and let go on it: that is nothing.
        send(WM_LBUTTONDOWN, 0, 0);
        send(WM_LBUTTONUP, 0, middle(BUTTON));
        assert_eq!(wish(), Wish::Wait);
        send(WM_LBUTTONDOWN, 0, middle(BUTTON));
        send(WM_LBUTTONUP, 0, middle(BUTTON));
        assert_eq!(wish(), Wish::GoOn);
        wants(Wish::Wait);
        // A key that was down before the window came is not for it.
        send(WM_KEYDOWN, usize::from(VK_RETURN), 1 << 30);
        assert_eq!(wish(), Wish::Wait);
        send(WM_CLOSE, 0, 0);
        assert_eq!(wish(), Wish::End);
        // SAFETY: plain questions.
        let there = || unsafe { IsWindow(window) } != 0;
        assert!(there());
        begins();
        over();
        let began = Instant::now();
        while there() && began.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!there() && WINDOW.load(Acquire) == 0);
        // (Nobody is there to hear it.)
        at(0.5, None, None);
        over();
    }
}
