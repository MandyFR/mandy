//! Leonida: the language of the F1 settings menu and the F3 overlay,
//! picked as the launcher picks its own (`tools/leonida_launcher.py`,
//! `pick_language`): `LEONIDA_LANGUAGE` (`en`, `fr`, `es`, `pt`, `de`,
//! `ru`; the launcher passes its "language" setting there) wins; unset or empty, the
//! Windows display language (`GetUserDefaultUILanguage`, its primary
//! language by the launcher's `WINDOWS_LANGUAGES`); anything else, English.
//!
//! The texts are keyed by their English wording ([`tr`]); the table
//! (`i18n_table.rs`) takes the launcher's translation where it has the same
//! English text, so both say the same thing. A text the table does not have
//! stays English. Technical words (DLSS, FSR, FG 2x, VRAM, fps, ms, GB,
//! Series S/X) are not translated, nor are the Details numbers of the F3
//! panel (support reads them) or the classic dot-letter menu (it has no
//! accented letters).

use std::sync::OnceLock;

use crate::i18n_table::TABLE;

/// The languages, in the launcher's order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    #[default]
    En,
    Fr,
    Es,
    Pt,
    De,
    Ru,
}

pub const LANGS: [Lang; 6] = [Lang::En, Lang::Fr, Lang::Es, Lang::Pt, Lang::De, Lang::Ru];

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Fr => "fr",
            Lang::Es => "es",
            Lang::Pt => "pt",
            Lang::De => "de",
            Lang::Ru => "ru",
        }
    }

    pub fn from_code(code: &str) -> Option<Lang> {
        LANGS
            .into_iter()
            .find(|l| l.code().eq_ignore_ascii_case(code.trim()))
    }

    /// The language of a Windows language id (its primary language, the low
    /// ten bits), as the launcher's `WINDOWS_LANGUAGES` maps them.
    pub fn from_windows(langid: u16) -> Option<Lang> {
        match langid & 0x3FF {
            0x09 => Some(Lang::En),
            0x0C => Some(Lang::Fr),
            0x0A => Some(Lang::Es),
            0x16 => Some(Lang::Pt),
            0x07 => Some(Lang::De),
            0x19 => Some(Lang::Ru),
            _ => None,
        }
    }
}

/// The language to show: the setting when it names one, else the system's,
/// else English (the launcher's `pick_language`).
pub fn pick(setting: Option<&str>, system: Option<Lang>) -> Lang {
    setting
        .and_then(Lang::from_code)
        .or(system)
        .unwrap_or(Lang::En)
}

/// The letters `lang`'s texts use past those every atlas holds
/// ([`crate::font::extra_chars`]): the painters ask for them first
/// ([`crate::style::Type::want`]), or they are drawn as `?`.
pub fn letters(lang: Lang) -> &'static str {
    match lang {
        Lang::Ru => "АБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдеёжзийклмнопрстуфхцчшщъыьэюя\u{2014}",
        Lang::Fr => "œ",
        Lang::En | Lang::Es | Lang::Pt | Lang::De => "",
    }
}

/// The Windows display language, if it is one of ours.
pub fn system() -> Option<Lang> {
    #[cfg(windows)]
    {
        // SAFETY: a plain query.
        let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
        Lang::from_windows(id)
    }
    #[cfg(not(windows))]
    None
}

/// The host's language now, by its tag (`fr`, `pt-BR`).
pub type HostLanguage = fn() -> &'static str;

static HOST_LANGUAGE: OnceLock<HostLanguage> = OnceLock::new();

/// Takes the host's language, which its settings menu may change while the
/// game runs: [`current`] follows it from then on. The first call wins; false
/// when one was already set.
pub fn set_host_language(language: HostLanguage) -> bool {
    HOST_LANGUAGE.set(language).is_ok()
}

/// Held by a test that changes the host's language, and by those that need it to stay.
#[cfg(test)]
pub(crate) static ONE_LANGUAGE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The language of a host's tag, by its primary part; English for one the
/// table has no column for.
fn of_tag(tag: &str) -> Lang {
    Lang::from_code(tag.split(['-', '_']).next().unwrap_or_default()).unwrap_or(Lang::En)
}

/// The language to show now: the host's ([`set_host_language`]); without one,
/// this run's, picked once.
pub fn current() -> Lang {
    if let Some(language) = HOST_LANGUAGE.get() {
        return of_tag(language());
    }
    static LANG: OnceLock<Lang> = OnceLock::new();
    *LANG.get_or_init(|| pick(std::env::var("LEONIDA_LANGUAGE").ok().as_deref(), system()))
}

/// The tag of the language to show now: the host's as it is (it has more languages than [`Lang`]), else that of
/// [`current`].
pub fn current_tag() -> &'static str {
    HOST_LANGUAGE.get().map_or_else(|| current().code(), |language| language())
}

/// The menu's own words (its key hints, marks and badges), as message keys of
/// the host's catalog (`locales/*.json`). Once a host gives its lookup
/// ([`set_host`]), these words come from that catalog, in the host's language.
pub const WORDS: &[(&str, &str)] = &[
    ("cards.back_to_default", "Back to default"),
    ("cards.change", "Change"),
    ("cards.choices", "Choices"),
    ("cards.choose", "Choose"),
    ("cards.choose_change", "Choose \u{b7} change"),
    ("cards.close", "Close"),
    ("cards.confirm", "Confirm"),
    ("cards.default", "Default"),
    ("cards.default_lower", "default"),
    ("cards.impact_high", "fps impact: high"),
    ("cards.impact_low", "fps impact: low"),
    ("cards.impact_medium", "fps impact: medium"),
    ("cards.live", "Live"),
    ("cards.more_above", "\u{2191} more"),
    ("cards.more_below", "\u{2193} more"),
    ("cards.no_figures", "No figures yet"),
    ("cards.now", "Right now"),
    ("cards.opens", "opens"),
    ("cards.page", "Page"),
    ("cards.recommended", "Recommended"),
    ("cards.restart", "Restart"),
    ("cards.title", "Settings \u{b7} F1"),
    ("cards.video_memory", "Video memory"),
];

/// A host catalog's lookup: the text of a message key in the host's current
/// language, `None` when it has no such key.
pub type HostLookup = fn(&str) -> Option<&'static str>;

static HOST: OnceLock<HostLookup> = OnceLock::new();

/// Takes the host's catalog for the menu's own words ([`WORDS`]). From then on
/// these words follow the host's language (which may change while the game
/// runs), not `LEONIDA_LANGUAGE` nor the crate's table; every other text
/// (the F3 panel's) is translated from the crate's table, in the language its
/// caller passes ([`current`]). The first call wins; false when a lookup was already set.
pub fn set_host(lookup: HostLookup) -> bool {
    HOST.set(lookup).is_ok()
}

/// For a word of [`WORDS`], its text through `lookup` (English when the host
/// lacks the key); `None` for any other text.
fn host_text(lookup: HostLookup, english: &str) -> Option<&str> {
    let (key, _) = WORDS.iter().find(|(_, en)| *en == english)?;
    Some(lookup(key).unwrap_or(english))
}

/// `english` in `lang`; English when the table has no translation. With a
/// host's catalog ([`set_host`]), a word of [`WORDS`] is the host's text
/// instead, whatever `lang`.
pub fn tr_in(lang: Lang, english: &str) -> &str {
    if let Some(&lookup) = HOST.get()
        && let Some(text) = host_text(lookup, english)
    {
        return text;
    }
    let column = match lang {
        Lang::En => return english,
        Lang::Fr => 0,
        Lang::Es => 1,
        Lang::Pt => 2,
        Lang::De => 3,
        Lang::Ru => 4,
    };
    match TABLE.iter().find(|(en, _)| *en == english) {
        Some((_, all)) if !all[column].is_empty() => all[column],
        _ => english,
    }
}

/// `english` in the language shown now ([`current`]).
pub fn tr(english: &str) -> &str {
    tr_in(current(), english)
}

/// [`tr`] with `{name}`s filled in.
pub fn trf(english: &str, values: &[(&str, &str)]) -> String {
    let mut out = tr(english).to_owned();
    for (name, value) in values {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

/// Whether the table has `english` (the renderer's tests check its texts with it).
pub fn known(english: &str) -> bool {
    TABLE.iter().any(|(en, _)| *en == english)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_languages_map_as_the_launcher_maps_them() {
        assert_eq!(
            Lang::from_windows(0x040C),
            Some(Lang::Fr),
            "French (France)"
        );
        assert_eq!(
            Lang::from_windows(0x0C0C),
            Some(Lang::Fr),
            "French (Canada)"
        );
        assert_eq!(Lang::from_windows(0x0409), Some(Lang::En));
        assert_eq!(Lang::from_windows(0x0C0A), Some(Lang::Es));
        assert_eq!(
            Lang::from_windows(0x0416),
            Some(Lang::Pt),
            "Portuguese (Brazil)"
        );
        assert_eq!(Lang::from_windows(0x0407), Some(Lang::De));
        assert_eq!(Lang::from_windows(0x0419), Some(Lang::Ru));
        assert_eq!(Lang::from_windows(0x0410), None, "Italian: not translated");
    }

    #[test]
    fn the_hosts_language_is_followed_as_it_changes() {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        assert_eq!(
            ["fr", "pt-BR", "de", "es", "ru", "en", "zh-CN", "pl", ""].map(of_tag),
            [
                Lang::Fr,
                Lang::Pt,
                Lang::De,
                Lang::Es,
                Lang::Ru,
                Lang::En,
                Lang::En,
                Lang::En,
                Lang::En
            ]
        );
        let _one = ONE_LANGUAGE.lock().unwrap_or_else(|e| e.into_inner());
        static NOW: AtomicUsize = AtomicUsize::new(0);
        assert!(set_host_language(|| ["fr", "en", "de"][NOW.load(Relaxed)]));
        assert_eq!(tr("ready"), tr_in(Lang::Fr, "ready"));
        NOW.store(1, Relaxed);
        assert_eq!(tr("ready"), "ready");
        NOW.store(2, Relaxed);
        assert_eq!(current(), Lang::De);
    }

    #[test]
    fn the_setting_wins_then_the_system_then_english() {
        assert_eq!(pick(Some("de"), Some(Lang::Fr)), Lang::De);
        assert_eq!(pick(Some(" FR "), None), Lang::Fr);
        assert_eq!(
            pick(Some(""), Some(Lang::Es)),
            Lang::Es,
            "empty: follow the system"
        );
        assert_eq!(
            pick(Some("it"), Some(Lang::Pt)),
            Lang::Pt,
            "a language we lack: the system's"
        );
        assert_eq!(pick(None, None), Lang::En);
        for l in LANGS {
            assert_eq!(Lang::from_code(l.code()), Some(l));
        }
    }

    #[test]
    fn every_text_has_every_language_and_once() {
        for (i, (en, all)) in TABLE.iter().enumerate() {
            assert!(!en.is_empty());
            for (column, t) in all.iter().enumerate() {
                assert!(!t.trim().is_empty(), "{en}: language {column} is missing");
                // The same `{names}` as the English.
                let names = |s: &str| s.matches('{').count();
                assert_eq!(names(t), names(en), "{en} / {t}");
            }
            assert!(
                TABLE[..i].iter().all(|(other, _)| other != en),
                "{en} twice"
            );
        }
    }

    #[test]
    fn every_letter_of_the_table_is_in_the_atlases_or_asked_for() {
        for (en, all) in TABLE {
            for (lang, text) in LANGS[1..].iter().zip(all) {
                for c in text.chars() {
                    assert!(
                        c.is_ascii()
                            || crate::font::extra_chars().any(|e| e == c)
                            || letters(*lang).contains(c),
                        "{lang:?}: {c:?} of {en}"
                    );
                }
            }
        }
    }

    fn fake_host(key: &str) -> Option<&'static str> {
        match key {
            "cards.close" => Some("Schließen (host)"),
            "cards.live" => Some("实时"),
            _ => None,
        }
    }

    #[test]
    fn a_host_catalog_gives_the_menu_words_and_leaves_the_rest() {
        assert_eq!(host_text(fake_host, "Close"), Some("Schließen (host)"));
        assert_eq!(host_text(fake_host, "Live"), Some("实时"));
        assert_eq!(
            host_text(fake_host, "Confirm"),
            Some("Confirm"),
            "a key the host lacks: English"
        );
        assert_eq!(
            host_text(fake_host, "Picture"),
            None,
            "not a menu word: left to the table (the F3 panel's words)"
        );
    }

    #[test]
    fn the_menu_words_have_valid_unique_keys_and_cover_the_painter() {
        for (i, (key, en)) in WORDS.iter().enumerate() {
            // The host catalog's key rule: dotted, lower-case ASCII, digits, '_'.
            assert!(
                key.contains('.')
                    && key.split('.').all(|p| !p.is_empty()
                        && p.bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')),
                "{key}"
            );
            assert!(
                WORDS[..i].iter().all(|(k, e)| k != key && e != en),
                "{key} / {en} twice"
            );
        }
        let painter = include_str!("settings.rs");
        for (key, en) in WORDS {
            let quoted = format!("{en:?}").replace("\u{b7}", "\\u{b7}");
            let quoted = quoted
                .replace('\u{2191}', "\\u{2191}")
                .replace('\u{2193}', "\\u{2193}");
            assert!(
                painter.contains(&quoted),
                "{key}: {en} is not a word of the painter"
            );
        }
    }

    #[test]
    fn a_text_the_table_lacks_stays_english() {
        assert_eq!(
            tr_in(Lang::Fr, "Not a text of the menu"),
            "Not a text of the menu"
        );
        assert_eq!(tr_in(Lang::Fr, "Picture"), "Image");
        assert_eq!(tr_in(Lang::En, "Picture"), "Picture");
        assert_eq!(
            tr_in(Lang::De, "Window shape"),
            "Fensterformat",
            "the launcher's wording"
        );
        assert_eq!(tr_in(Lang::Ru, "Frame generation"), "Генерация кадров");
        assert!(known("Live") && !known("nothing of the kind"));
    }
}
