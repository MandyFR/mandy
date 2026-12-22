//! The trainer's texts in the languages the launcher and the F1 menu speak, by their English wording: the menu
//! follows the language chosen there ([`crate::i18n::current`]), and shows the English for a language or a text that
//! is not here. Taken apart from [`crate::i18n`], whose table is the F1 menu's.
//!
//! [`tr`] also knows texts with something filled in (`Asked for {}.`) and the labels of animals (`Shark, bull 2`:
//! the animal is translated, its kind stays as the title names it).

use crate::i18n::current_tag;
use crate::model::{Right, View};

mod table;
use table::{ANIMALS, FILLED, MARKS, TABLE};

/// The languages of the tables, as the launcher names them.
const LANGUAGES: [&str; 10] = ["fr", "es", "pt", "de", "it", "pl", "tr", "ru", "zh-CN", "zh-TW"];

/// An English text with its translations, in the order of [`LANGUAGES`].
type Entry = (&'static str, [&'static str; LANGUAGES.len()]);

/// The column of the language `tag` in the tables: its own, else that of its primary part (`pt-BR`: `pt`);
/// `None` for English, which is the key, and for a language that is not here.
fn column(tag: &str) -> Option<usize> {
    let find = |tag: &str| LANGUAGES.iter().position(|l| l.eq_ignore_ascii_case(tag));
    find(tag).or_else(|| find(tag.split(['-', '_']).next().unwrap_or_default()))
}

/// `english` in the language shown now.
pub fn tr(english: &str) -> String {
    tr_in(current_tag(), english)
}

/// Whether the menu has this text's translations (for the tests of what adds pages to it).
pub fn has(english: &str) -> bool {
    TABLE.iter().any(|(en, _)| *en == english)
}

/// `english` in the language `tag`.
pub fn tr_in(tag: &str, english: &str) -> String {
    column(tag).and_then(|at| translated(at, english)).unwrap_or_else(|| english.to_owned())
}

fn translated(at: usize, english: &str) -> Option<String> {
    if let Some((_, to)) = TABLE.iter().find(|(en, _)| *en == english) {
        return Some(to[at].to_owned());
    }
    for (en, to) in FILLED {
        let (start, end) = en.split_once("{}").unwrap_or((en, ""));
        if let Some(inner) = english.strip_prefix(start).and_then(|rest| rest.strip_suffix(end)) {
            return Some(to[at].replace("{}", &translated(at, inner).unwrap_or_else(|| inner.to_owned())));
        }
    }
    // An animal: its name up to a comma, a number or `(female)`.
    let end = english.find(|c: char| matches!(c, ',' | '(' | '0'..='9')).unwrap_or(english.len());
    let name = english[..end].trim_end();
    let (_, to) = ANIMALS.iter().find(|(en, _)| *en == name)?;
    let mut rest = english[name.len()..].to_owned();
    for (en, to) in MARKS {
        rest = rest.replace(en, to[at]);
    }
    Some(format!("{}{rest}", to[at]))
}

/// `view` with its texts in the language shown now.
pub fn view(view: View) -> View {
    view_in(current_tag(), view)
}

fn view_in(lang: &str, mut view: View) -> View {
    if column(lang).is_none() {
        return view;
    }
    view.caption = tr_in(lang, &view.caption);
    for above in &mut view.path {
        *above = tr_in(lang, above);
    }
    view.footer = tr_in(lang, &view.footer);
    for r in &mut view.rows {
        r.label = tr_in(lang, &r.label);
        if let Right::Value(v) = &mut r.right {
            *v = tr_in(lang, v);
        }
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;

    #[test]
    fn every_text_of_the_menu_but_the_names_is_translated() {
        let mut missing = std::collections::BTreeSet::new();
        // A text is in the tables with all its languages.
        let french = |text: &str| translated(0, text);
        for page in crate::tree::pages() {
            for item in &page.items {
                let named = ["spawn.v.", "skin.m.", "ped.m.", "weapons.give.", "teleport.place."].iter().any(|start| item.id.starts_with(start));
                let mut texts = vec![page.title, item.help];
                texts.extend((!named).then_some(item.label));
                if let Kind::Choice(options) = item.kind {
                    texts.extend(options);
                }
                missing.extend(texts.into_iter().filter(|t| t.parse::<u32>().is_err() && !t.is_empty() && french(t).is_none()));
            }
        }
        // The same word in both languages.
        for same in ["Cruisers", "Drones", "Jets", "Muscle", "Quads", "Scooters", "Service", "Sports", "Super", "Trains",
            "Vans", "Vice Neon", "Miami Pink", "Synthwave", "75 %", "50 %", "25 %"] {
            missing.remove(same);
        }
        assert!(missing.is_empty(), "{missing:#?}");
    }

    #[test]
    fn filled_texts_and_animals_read_in_each_language_and_stay_in_english() {
        assert_eq!(tr_in("fr", "Asked for Shark, bull 2."), "Demandé : Requin, bull 2.");
        assert_eq!(tr_in("fr", "Dog, boxer (female)"), "Chien, boxer (femelle)");
        assert_eq!(tr_in("fr", "Mandy"), "Mandy");
        assert_eq!(tr_in("en", "Player"), "Player");
        // A number a page shows stays as it is written, a nought as the next one.
        assert_eq!((tr_in("fr", "0.0"), tr_in("fr", "0.1")), ("0.0".to_owned(), "0.1".to_owned()));
        assert_eq!(tr_in("de", "Dog, boxer (female)"), "Hund, boxer (weiblich)");
        for lang in LANGUAGES {
            assert_ne!(tr_in(lang, "Player"), "Player");
        }
    }

    #[test]
    fn each_language_of_the_launcher_has_its_column() {
        // The host's catalogs (`locales/*.json`).
        for tag in ["de", "es", "fr", "it", "pl", "pt-BR", "ru", "tr", "zh-CN", "zh-TW"] {
            assert!(column(tag).is_some(), "{tag}");
        }
        assert_ne!(column("zh-CN"), column("zh-TW"));
        assert_eq!((column("en"), column("ja")), (None, None));
    }

    #[test]
    fn every_translation_is_there_and_keeps_what_is_filled_in() {
        for (en, to) in FILLED.iter().chain(TABLE).chain(ANIMALS) {
            for text in to {
                assert!(!text.trim().is_empty(), "{en}");
                assert_eq!(text.matches("{}").count(), en.matches("{}").count(), "{en}");
            }
        }
    }

    #[test]
    fn no_text_is_there_twice() {
        let mut seen = std::collections::HashSet::new();
        for (en, _) in TABLE {
            assert!(seen.insert(*en), "{en} twice");
        }
    }
}
