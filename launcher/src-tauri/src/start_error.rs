//! A launcher that cannot open has no window to say why in, and no console: a message box says it.

use std::{
    panic,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use crate::config::Config;

static OPENED: AtomicBool = AtomicBool::new(false);
/// The player's own choice of language, once it is read ([`speak`]).
static LANGUAGE: Mutex<String> = Mutex::new(String::new());

/// The box's text by language; WebView2 is by far the most common cause. (On Linux without its last paragraph.)
const TEXTS: &[(&str, &str)] = &[
    (
        "en",
        "Mandy could not open.\n\n{error}\n\nIt is often Microsoft's WebView2, which draws Mandy's window: install \"WebView2 Runtime\" from Microsoft's site, then open Mandy again.",
    ),
    (
        "fr",
        "Mandy n’a pas pu s’ouvrir.\n\n{error}\n\nC’est souvent WebView2 de Microsoft, qui dessine la fenêtre de Mandy\u{a0}: installe «\u{a0}WebView2 Runtime\u{a0}» depuis le site de Microsoft, puis rouvre Mandy.",
    ),
    (
        "de",
        "Mandy konnte nicht geöffnet werden.\n\n{error}\n\nOft liegt es an WebView2 von Microsoft, das das Fenster von Mandy zeichnet: Installieren Sie „WebView2 Runtime“ von der Microsoft-Website und öffnen Sie Mandy erneut.",
    ),
    (
        "es",
        "Mandy no pudo abrirse.\n\n{error}\n\nSuele ser WebView2 de Microsoft, que dibuja la ventana de Mandy: instala «WebView2 Runtime» desde la web de Microsoft y vuelve a abrir Mandy.",
    ),
    (
        "pt",
        "O Mandy não conseguiu abrir.\n\n{error}\n\nCostuma ser o WebView2 da Microsoft, que desenha a janela do Mandy: instale o \"WebView2 Runtime\" pelo site da Microsoft e abra o Mandy de novo.",
    ),
    (
        "ru",
        "Не удалось открыть Mandy.\n\n{error}\n\nЧасто причина в WebView2 от Microsoft, который рисует окно Mandy: установите «WebView2 Runtime» с сайта Microsoft и снова откройте Mandy.",
    ),
];

/// Before the window is there, a panic of the main thread is shown: Tauri ends a start that failed with one.
pub fn watch() {
    let before = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        before(info);
        if OPENED.load(Ordering::SeqCst) || thread::current().name() != Some("main") {
            return;
        }
        let said = info.payload();
        let said = said.downcast_ref::<String>().map(String::as_str).or_else(|| said.downcast_ref::<&str>().copied());
        show(said.unwrap_or("?"));
    }));
}

/// Takes the language saved in the launcher's folder `base`.
pub fn speak(base: &Path) {
    if let Some(config) = Config::saved_in(base) {
        *LANGUAGE.lock().unwrap() = config.language;
    }
}

/// The window is there: it says what goes wrong from now on.
pub fn opened() {
    OPENED.store(true, Ordering::SeqCst);
}

fn text(language: &str, error: &str) -> String {
    let (_, text) = TEXTS.iter().find(|(code, _)| *code == language).unwrap_or(&TEXTS[0]);
    let text = if cfg!(windows) { text } else { text.rsplit_once("\n\n").map_or(*text, |(text, _)| text) };
    let error: String = error.trim().chars().take(600).collect();
    text.replace("{error}", &error)
}

pub fn show(error: &str) {
    let chosen = LANGUAGE.try_lock().map(|language| language.clone()).unwrap_or_default();
    let text = text(if chosen.is_empty() { of_the_system() } else { &chosen }, error);
    #[cfg(windows)]
    {
        use windows::{
            Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW},
            core::{HSTRING, w},
        };
        // SAFETY: two strings with their end, no owner window.
        unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Mandy"), MB_OK | MB_ICONERROR | MB_SETFOREGROUND) };
    }
    #[cfg(not(windows))]
    {
        eprintln!("{text}");
        // The desktop's own program for it, GNOME's or KDE's; the launcher has no toolkit it can count on now.
        let desktop = ["DISPLAY", "WAYLAND_DISPLAY"].into_iter().any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
        // (The first start with a driver is tried twice: the second one says it.)
        #[cfg(target_os = "linux")]
        let desktop = desktop && !crate::render::is_watched();
        for (program, before) in BOXES.iter().filter(|_| desktop) {
            let (mut shown, began) = (crate::process::command(program), std::time::Instant::now());
            let ended = shown.args(*before).arg(&text).stderr(std::process::Stdio::null()).status();
            // (One closed by its cross says that it failed, but it was there to be read; without a desktop it fails at once.)
            if ended.is_ok_and(|status| status.success() || began.elapsed().as_secs() >= 1) {
                break;
            }
        }
    }
}

/// What shows a text in a window, best first, and its arguments before the text. (None takes it for markup.) The last says
/// it in the desktop's notifications.
#[cfg(not(windows))]
const BOXES: &[(&str, &[&str])] = &[
    ("zenity", &["--error", "--no-markup", "--title=Mandy", "--text"]),
    ("kdialog", &["--title", "Mandy", "--error"]),
    ("notify-send", &["--app-name=Mandy", "--urgency=critical", "Mandy"]),
];

/// The system's language, as the window follows it; English for one Mandy is not translated in.
#[cfg(not(windows))]
fn of_the_system() -> &'static str {
    let set = |name| std::env::var(name).ok().filter(|value: &String| !value.is_empty());
    of_locale(&["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(set).unwrap_or_default())
}

/// Of `de_AT.UTF-8`, `de`.
#[cfg(any(not(windows), test))]
fn of_locale(locale: &str) -> &'static str {
    let code = locale.split(['_', '.', '@']).next().unwrap_or_default();
    TEXTS.iter().map(|(known, _)| *known).find(|known| *known == code).unwrap_or("en")
}

/// Windows' own language, as the window follows it; English for one Mandy is not translated in.
#[cfg(windows)]
fn of_the_system() -> &'static str {
    // SAFETY: no arguments.
    match unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff {
        0x07 => "de",
        0x0a => "es",
        0x0c => "fr",
        0x16 => "pt",
        0x19 => "ru",
        _ => "en",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_speaks_every_language_of_the_window() {
        for language in crate::config::LANGUAGES {
            assert!(TEXTS.iter().any(|(code, _)| code == language), "{language}");
            let text = text(language, " WebView2 error: not found (0x80070002)\n");
            assert!(text.contains("\n\nWebView2 error: not found (0x80070002)"), "{text}");
            assert_eq!(text.contains("WebView2 Runtime"), cfg!(windows), "{text}");
            assert!(!text.contains('{'), "{text}");
        }
        assert_eq!(text("", "x"), text("en", "x"));
        assert!(TEXTS.iter().any(|(code, _)| *code == of_the_system()));
        for (locale, code) in [("de_AT.UTF-8", "de"), ("pt_BR", "pt"), ("ru", "ru"), ("fr@euro", "fr"), ("C.UTF-8", "en"), ("nl_NL", "en"), ("", "en")] {
            assert_eq!(of_locale(locale), code, "{locale}");
        }
    }

    /// The saved language is the one spoken.
    #[test]
    fn the_saved_language_is_spoken() {
        let base = tempfile::tempdir().unwrap();
        speak(base.path());
        assert_eq!(*LANGUAGE.lock().unwrap(), "");
        std::fs::write(base.path().join("launcher-config.json"), r#"{"language": "ru"}"#).unwrap();
        speak(base.path());
        assert_eq!(*LANGUAGE.lock().unwrap(), "ru");
    }
}
