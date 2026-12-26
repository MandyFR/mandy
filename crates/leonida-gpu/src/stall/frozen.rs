//! Says on the screen why the picture is frozen: the card has stopped answering, or the frame stands for shaders.
//!
//! A card that stands at a wait nobody ends is not reset by Windows: the last picture stays, the sound goes on, and the
//! title ends itself half a minute later (`+0x23cf683` in 1.0.2.1; up to two minutes and a half where its watchdog is
//! fed, [`super::feed`]), which reads as a crash. Nothing of ours ends the run: a wait may end after all, and no time
//! says for sure that it will not. The player is told what happens, from ten seconds on, and it goes with the first new
//! frame. So with a call of ours that stands in the card's driver.
//!
//! A frame that stands for pipelines being made ends for sure, and may take half a minute where many are missing (a new
//! version, a player who did not have them prepared): told after five seconds, with what prepares them before the game.
//! Windows' own "not responding" is off for the game ([`no_ghost`]), so nothing else says anything then.
//!
//! The layer's overlay is drawn by the card that stands, so this is a small window of Windows' own, on a thread of its
//! own: over the game only while the game is in front, never active, and clicks go through it. `LEONIDA_CARD_NOTICE=0`:
//! never.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, EndPaint, FONT_CHARSET, FONT_CLIP_PRECISION,
    FONT_OUTPUT_PRECISION, FONT_QUALITY, GetDC, GetMonitorInfoW, GetTextExtentPoint32W, HFONT, HGDIOBJ,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, PAINTSTRUCT, ReleaseDC, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT, TextOutW,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow, GetMessageW,
    GetWindowThreadProcessId, LWA_ALPHA, MSG, PostQuitMessage, RegisterClassW, SW_SHOWNOACTIVATE,
    SetLayeredWindowAttributes, SetTimer, ShowWindow, WM_DESTROY, WM_PAINT, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

/// Looks in a row, ten a second, at a card that has held a thread for five seconds ([`super::card_holds`]). Counted, not timed: a
/// PC that slept comes back to a wait of hours.
const LOOKS: u32 = 50;

/// What the frozen picture stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    Card,
    Shaders,
}

impl Why {
    /// Of a frame that does not end: the card (or its driver) holds a thread, or pipelines being made have held the
    /// frame for five seconds.
    pub(super) fn of(card: bool, shaders: bool) -> Option<Why> {
        if card { Some(Why::Card) } else { shaders.then_some(Why::Shaders) }
    }

    /// The looks in a row it is said after: the shaders at once, as nothing is wrong.
    fn looks(self) -> u32 {
        match self {
            Why::Card => LOOKS,
            Why::Shaders => 1,
        }
    }

    /// The keys of its lines (`locales/*.json`).
    fn lines(self) -> [&'static str; 2] {
        match self {
            Why::Card => ["notice.card.stopped", "notice.card.what_to_do"],
            Why::Shaders => ["notice.shaders.being_made", "notice.shaders.what_to_do"],
        }
    }
}

#[derive(Default)]
pub(super) struct Frozen {
    looks: u32,
    last: Option<Why>,
}

impl Frozen {
    /// A look of the stall thread: why no frame begins, if it is known.
    pub(super) fn look(&mut self, why: Option<Why>) {
        show(why.filter(|_| self.due(why, wanted) && game_in_front().is_some()));
    }

    fn due(&mut self, why: Option<Why>, wanted: impl FnOnce() -> bool) -> bool {
        self.looks = if why.is_some() && why == self.last { self.looks.saturating_add(1) } else { u32::from(why.is_some()) };
        self.last = why;
        why.is_some_and(|why| self.looks >= why.looks()) && wanted()
    }
}

fn wanted() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_CARD_NOTICE"))
}

/// Keeps Windows from putting its own window ("not responding") in the place of the game's when the thread that has it
/// takes no message for five seconds. For the whole process, called before the title makes its window.
///
/// The title takes its messages between frames, so a frame that stands is enough: a load, a shader. Windows then
/// covers the game with a copy of its last picture whose cross ends the process at once, and players took that for the
/// game's end (`0xcfffffff`, an RTX 3060 Ti 25 s into the first frame of the world). Without it the last picture
/// stays the game's own window, for a recorder too, and the cross and Alt+F4 wait in its queue until the frame has
/// ended. One that never ends is the title's watchdog's (30 s, or up to 2 min 30 s where it is fed); the launcher's
/// STOP and the Task Manager end it at any time.
pub fn no_ghost() {
    // SAFETY: a plain call.
    unsafe { windows::Win32::UI::WindowsAndMessaging::DisableProcessWindowsGhosting() };
    tracing::info!("window: Windows does not take the game for hung while a frame stands (no \"not responding\" window)");
}

/// The game's window, if it is the one in front.
fn game_in_front() -> Option<HWND> {
    let mut process = 0;
    // SAFETY: plain queries, which send the window (its thread may stand) no message.
    let front = unsafe {
        let front = GetForegroundWindow();
        GetWindowThreadProcessId(front, Some(&mut process));
        front
    };
    (process == std::process::id()).then_some(front)
}

/// Odd while the window is to be there; a window goes once this is no longer its own number.
static TURN: AtomicU32 = AtomicU32::new(0);

/// Puts the window on the screen, with the lines for `why`, or takes it away.
fn show(why: Option<Why>) {
    let turn = TURN.load(Ordering::Acquire);
    if (turn % 2 == 1) == why.is_some() {
        return;
    }
    TURN.store(turn.wrapping_add(1), Ordering::Release);
    let Some(why) = why else { return };
    match why {
        Why::Card => tracing::warn!("card wait: the player is told on the screen that the card has stopped answering (LEONIDA_CARD_NOTICE=0: never)"),
        Why::Shaders => tracing::info!("pipelines: the player is told on the screen that a frame stands for shaders being made (LEONIDA_CARD_NOTICE=0: never)"),
    }
    let lines = why.lines().map(leonida_core::i18n::text);
    let game = game_in_front().map_or(0, |game| game.0 as usize);
    let made = std::thread::Builder::new().name("leonida-card-notice".into()).spawn(move || {
        // SAFETY: a window of this thread's own, whose messages it takes until it is gone.
        if let Err(error) = unsafe { window(turn.wrapping_add(1), &lines, HWND(game as *mut _)) } {
            tracing::warn!(%error, "card wait: no window for the notice");
        }
    });
    if let Err(error) = made {
        tracing::warn!(%error, "card wait: no thread for the notice");
    }
}

/// What the window paints: its lines, its font, and their height with the margin.
struct Said {
    lines: Vec<Vec<u16>>,
    font: usize,
    line: i32,
    margin: i32,
}

static SAID: Mutex<Option<Said>> = Mutex::new(None);

unsafe fn window(turn: u32, lines: &[&str], game: HWND) -> windows::core::Result<()> {
    unsafe {
        let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(game, MONITOR_DEFAULTTONEAREST), &mut monitor);
        let RECT { left, top, right, bottom } = monitor.rcMonitor;
        let line = ((bottom - top) / 36).max(20);
        let margin = line * 3 / 4;
        let font = CreateFontW(
            line * 3 / 4, 0, 0, 0, 600, 0, 0, 0, FONT_CHARSET(1), FONT_OUTPUT_PRECISION(0), FONT_CLIP_PRECISION(0),
            FONT_QUALITY(5), 0, w!("Segoe UI"),
        );
        let lines: Vec<Vec<u16>> = lines.iter().map(|l| l.encode_utf16().collect()).collect();
        let wide = widest(font, &lines);
        let high = line * lines.len() as i32 + 2 * margin;
        *SAID.lock().unwrap_or_else(|e| e.into_inner()) = Some(Said { lines, font: font.0 as usize, line, margin });
        let module = GetModuleHandleW(None)?.into();
        let class = w!("LeonidaCardNotice");
        let paper = CreateSolidBrush(COLORREF(0x0010_1010));
        // (Registered once a process: the second time it is there.)
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: module,
            hbrBackground: paper,
            lpszClassName: class,
            ..Default::default()
        });
        let width = wide + 2 * margin;
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class, w!(""), WS_POPUP,
            left + (right - left - width) / 2, top + (bottom - top) / 8, width, high,
            None, None, Some(module), None,
        )?;
        SetLayeredWindowAttributes(hwnd, COLORREF(0), 235, LWA_ALPHA)?;
        SetTimer(Some(hwnd), 1, 100, None);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if message.message == WM_TIMER && TURN.load(Ordering::Acquire) != turn {
                let _ = DestroyWindow(hwnd);
                continue;
            }
            DispatchMessageW(&message);
        }
        let _ = DeleteObject(HGDIOBJ(font.0));
        Ok(())
    }
}

unsafe fn widest(font: HFONT, lines: &[Vec<u16>]) -> i32 {
    unsafe {
        let screen = GetDC(None);
        let before = SelectObject(screen, HGDIOBJ(font.0));
        let width = |line: &Vec<u16>| {
            let mut size = SIZE::default();
            let _ = GetTextExtentPoint32W(screen, line, &mut size);
            size.cx
        };
        let widest = lines.iter().map(width).max().unwrap_or(0);
        SelectObject(screen, before);
        ReleaseDC(None, screen);
        widest
    }
}

unsafe extern "system" fn on_message(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                if let Some(said) = SAID.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                    let before = SelectObject(dc, HGDIOBJ(said.font as *mut _));
                    SetBkMode(dc, TRANSPARENT);
                    // As the overlay's notices: the first line amber, the others light.
                    for (i, line) in said.lines.iter().enumerate() {
                        SetTextColor(dc, COLORREF(if i == 0 { 0x0040_B4FF } else { 0x00E6_E6E6 }));
                        let _ = TextOutW(dc, said.margin, said.margin + said.line * i as i32, line);
                    }
                    SelectObject(dc, before);
                }
                let _ = EndPaint(hwnd, &paint);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_said_after_a_long_wait_only_and_goes_with_the_first_frame() {
        let mut frozen = Frozen::default();
        let mut run = |stands: bool, looks: u32| (0..looks).filter(|_| frozen.due(Why::of(stands, false), || true)).count();
        // A run that goes on, and the long frames of a load or of a PC that slept: one look at a wait of hours.
        assert_eq!(run(false, 3600), 0);
        assert_eq!(run(true, LOOKS - 1), 0);
        assert_eq!(run(false, 1), 0);
        assert_eq!(run(true, LOOKS - 1), 0);
        assert_eq!(run(true, 100), 100);
        assert_eq!(run(false, 1), 0, "a new frame");
        assert_eq!(run(true, 1), 0);
        let mut off = Frozen::default();
        assert!((0..3600).all(|_| !off.due(Some(Why::Card), || false)), "LEONIDA_CARD_NOTICE=0");
    }

    /// Shaders are told of at the first look, the card after its fifty also where the frame stood for shaders before.
    #[test]
    fn a_frame_that_stands_for_shaders_is_told_at_once_and_apart_from_the_card() {
        assert_eq!([Why::of(false, false), Why::of(false, true), Why::of(true, true)], [None, Some(Why::Shaders), Some(Why::Card)]);
        let mut frozen = Frozen::default();
        assert!(frozen.due(Some(Why::Shaders), || true));
        let card = (0..LOOKS).filter(|_| frozen.due(Some(Why::Card), || true)).count();
        assert_eq!(card, 1, "its own fifty looks");
        assert!(!frozen.due(None, || true));
        assert_ne!(Why::Card.lines(), Why::Shaders.lines());
    }

    #[test]
    fn its_lines_are_there_in_every_language_and_fit() {
        for why in [Why::Card, Why::Shaders] {
            crate::rt_notice::tests::fit(&why.lines());
        }
    }

    /// The window itself, for two seconds: seen, on top, and what was in front stays in front.
    #[test]
    #[ignore = "puts a window on the screen for two seconds"]
    fn the_window_is_seen_and_takes_nothing() {
        use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GWL_EXSTYLE, GetWindowLongW, IsWindowVisible};
        // SAFETY: plain queries.
        unsafe {
            let front = GetForegroundWindow();
            show(Some(Why::Card));
            std::thread::sleep(std::time::Duration::from_secs(2));
            let ours = FindWindowW(w!("LeonidaCardNotice"), None).expect("the window");
            assert!(IsWindowVisible(ours).as_bool());
            assert_ne!(GetWindowLongW(ours, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0, 0);
            assert_ne!(GetForegroundWindow(), ours);
            assert_eq!(GetForegroundWindow(), front);
            show(None);
            std::thread::sleep(std::time::Duration::from_millis(500));
            assert!(FindWindowW(w!("LeonidaCardNotice"), None).is_err(), "gone");
        }
    }
}
