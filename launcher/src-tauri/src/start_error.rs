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

/// The box's text by language; WebView2 is by far the most common cause.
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
    let error: String = error.trim().chars().take(600).collect();
    text.replace("{error}", &error)
}

pub fn show(error: &str) {
    let chosen = LANGUAGE.try_lock().map(|language| language.clone()).unwrap_or_default();
    let text = text(if chosen.is_empty() { of_windows() } else { &chosen }, error);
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
    eprintln!("{text}");
}

/// Windows' own language, as the window follows it; English for one Mandy is not translated in.
fn of_windows() -> &'static str {
    #[cfg(windows)]
    // SAFETY: no arguments.
    let primary = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff;
    #[cfg(not(windows))]
    let primary = 0;
    match primary {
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
            assert!(text.contains("\n\nWebView2 error: not found (0x80070002)\n\n"), "{text}");
            assert!(text.contains("WebView2 Runtime") && !text.contains('{'), "{text}");
        }
        assert_eq!(text("", "x"), text("en", "x"));
        assert!(TEXTS.iter().any(|(code, _)| *code == of_windows()));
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
