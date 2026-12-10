//! Leonida: the language of the F1 settings menu and the F3 overlay,
//! picked as the launcher picks its own (`tools/leonida_launcher.py`,
//! `pick_language`): `LEONIDA_LANGUAGE` (`en`, `fr`, `es`, `pt`, `de`; the
//! launcher passes its "language" setting there) wins; unset or empty, the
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
}

pub const LANGS: [Lang; 5] = [Lang::En, Lang::Fr, Lang::Es, Lang::Pt, Lang::De];

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Fr => "fr",
            Lang::Es => "es",
            Lang::Pt => "pt",
            Lang::De => "de",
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

/// The language of this run, picked once.
pub fn current() -> Lang {
    static LANG: OnceLock<Lang> = OnceLock::new();
    *LANG.get_or_init(|| pick(std::env::var("LEONIDA_LANGUAGE").ok().as_deref(), system()))
}

/// `english` in `lang`; English when the table has no translation.
pub fn tr_in(lang: Lang, english: &str) -> &str {
    let column = match lang {
        Lang::En => return english,
        Lang::Fr => 0,
        Lang::Es => 1,
        Lang::Pt => 2,
        Lang::De => 3,
    };
    match TABLE.iter().find(|(en, _)| *en == english) {
        Some((_, all)) if !all[column].is_empty() => all[column],
        _ => english,
    }
}

/// `english` in this run's language.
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
        assert_eq!(Lang::from_windows(0x0410), None, "Italian: not translated");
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
        assert!(known("Live") && !known("nothing of the kind"));
    }
}
