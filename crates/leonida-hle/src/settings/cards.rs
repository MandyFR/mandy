//! The settings menu as cards (`leonida_menu::settings`): the same tabs,
//! rows, values and help as the new look (`super::look`), read from its view
//! so that every text and translation stays the menu's, and given to the
//! cards' painter as a [`MenuView`]. What the look's view does not say, the
//! card's mark (at once, at the next start, or only told), is read here from
//! the row itself.
//!
//! Not shown yet: this only builds the view (the style that paints it comes
//! next).

use leonida_game::settings::When;
use leonida_menu::i18n::Lang;
use leonida_menu::settings::{Detail, Device, Entry, Mark, MenuView, Setting, Tone};

use super::State;
use super::look::{self, Item, Line};

/// The mark of a row: whether its change takes effect at once, at the next
/// start, or whether it only tells (fixed elsewhere, or an action).
fn mark_of(s: &State, item: Item) -> Mark {
    match item {
        Item::Opt(o) => {
            let opt = &s.opts[o];
            if opt.env.is_some() {
                Mark::Info
            } else {
                match opt.when(s.live) {
                    When::Now | When::Reset => Mark::Live,
                    When::Start(_) => Mark::Restart,
                }
            }
        }
        Item::Start(i) => {
            if super::extra::fixed(i) {
                Mark::Info
            } else if look::start_is_live(super::extra::STARTS[i].key) {
                Mark::Live
            } else {
                Mark::Restart
            }
        }
        Item::Console if super::menu::console_fixed() => Mark::Info,
        Item::Style | Item::See | Item::Text => Mark::Live,
        Item::Heap | Item::Console | Item::KeyboardDriving => Mark::Restart,
        Item::Export | Item::Import | Item::Restart => Mark::Info,
    }
}

/// Whether a row's value is fixed this run (by the environment or the
/// command line): nothing to choose, every value dimmed. A row the look only
/// dims because it is unused with these settings stays editable.
fn fixed(s: &State, item: Item) -> bool {
    match item {
        Item::Opt(o) => s.opts[o].env.is_some(),
        Item::Start(i) => super::extra::fixed(i),
        Item::Console => super::menu::console_fixed(),
        _ => false,
    }
}

/// The tone of what a row's notes say of it: applies now, waits, or only
/// tells.
fn tone_of(mark: Mark) -> Tone {
    match mark {
        Mark::Live => Tone::Ok,
        Mark::Restart => Tone::Warn,
        Mark::Info => Tone::Info,
    }
}

/// The detail panel's lines from the look's notes: the part before a tab
/// says how the row stands (in the row's tone), the part after it is plain
/// help.
fn status_of(notes: &[String], tone: Tone) -> Vec<(String, Tone)> {
    notes
        .iter()
        .flat_map(|n| {
            let (head, rest) = n.split_once('\t').unwrap_or((n.as_str(), ""));
            let head = head.trim();
            let rest = rest.trim();
            [(head, tone), (rest, Tone::Info)]
                .into_iter()
                .filter(|(t, _)| !t.is_empty())
                .map(|(t, tone)| (t.to_owned(), tone))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The menu as cards, for the tab and row the cursor is on.
// Shown by the cards style, the next change; until then only the tests call it.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn menu_view(s: &State) -> MenuView {
    let tabs = look::tabs(s);
    let v = look::view(s);
    let tab = v.tab.min(tabs.len().saturating_sub(1));
    let items = look::rows(&tabs[tab]);
    let mut sections = tabs[tab].sections.iter();
    let mut items = items.into_iter();
    let mut entries = Vec::with_capacity(v.lines.len());
    let mut picked_item = None;
    for line in &v.lines {
        match line {
            Line::Heading(_) => {
                // The section's own title, not the look's upper-cased one.
                let title = sections
                    .next()
                    .map_or("", |sec| leonida_core::i18n::text(sec.title));
                entries.push(Entry::Group(title.to_owned()));
            }
            Line::Row {
                label,
                value,
                values,
                pending,
                ..
            } => {
                let item = items.next();
                if entries.len() == v.picked {
                    picked_item = item;
                }
                let mark = item.map_or(Mark::Info, |i| mark_of(s, i));
                let chosen = values.iter().position(|x| x == value);
                // An option's first value is its default (the game's or ours).
                let default =
                    matches!(item, Some(Item::Opt(o)) if s.opts[o].env.is_none()).then_some(0);
                entries.push(Entry::Setting(Setting {
                    label: label.clone(),
                    help: String::new(),
                    values: values.clone(),
                    chosen,
                    shown: value.clone(),
                    mark,
                    changed: *pending,
                    disabled: if item.is_some_and(|i| fixed(s, i)) {
                        vec![true; values.len()]
                    } else {
                        Vec::new()
                    },
                    impact: None,
                    default,
                }));
            }
        }
    }
    // The help stands in the detail panel only (a card's own help would
    // change its height as the cursor moves).
    let selected = matches!(entries.get(v.picked), Some(Entry::Setting(_))).then_some(v.picked);
    let detail = selected.and_then(|at| match &entries[at] {
        Entry::Setting(card) => Some(Detail {
            title: card.label.clone(),
            text: v.help_text.clone(),
            choices: v.options.iter().map(|(name, _)| name.clone()).collect(),
            chosen: v.options.iter().position(|(_, on)| *on),
            disabled: if picked_item.is_some_and(|i| fixed(s, i)) {
                vec![true; v.options.len()]
            } else {
                Vec::new()
            },
            default: card.default,
            status: status_of(&v.notes, tone_of(card.mark)),
        }),
        Entry::Group(_) => None,
    });
    MenuView {
        pages: tabs
            .iter()
            .map(|t| leonida_core::i18n::text(t.name).to_owned())
            .collect(),
        page: tab,
        lead: String::new(),
        note: v.foot_note.clone().map(|n| (n, false)),
        entries,
        selected,
        buttons: Vec::new(),
        button: None,
        device: if v.pad { Device::Pad } else { Device::Keyboard },
        // The menu's own words come from the host's catalog (`set_host`).
        lang: Lang::En,
        detail,
        hover: None,
        first: None,
        summary: Vec::new(),
        pending: None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Opt, State, file, menu};
    use super::*;
    use leonida_game::settings::{Page, SETTINGS};
    use std::path::PathBuf;

    fn state(env_key: Option<&str>) -> State {
        let opts = SETTINGS
            .iter()
            .map(|def| Opt {
                def,
                wanted: None,
                running: None,
                queued: None,
                title: None,
                env: (Some(def.key) == env_key).then(|| ("fixed".to_owned(), 1.0)),
            })
            .collect();
        State {
            path: PathBuf::new(),
            file: file::File::parse(""),
            opts,
            menu: menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
        }
    }

    fn cards(v: &MenuView) -> Vec<&Setting> {
        v.entries
            .iter()
            .filter_map(|e| match e {
                Entry::Setting(c) => Some(c),
                Entry::Group(_) => None,
            })
            .collect()
    }

    #[test]
    fn every_option_is_a_card_once_across_the_tabs() {
        let mut s = state(None);
        let n = look::tabs(&s).len();
        let mut labels: Vec<String> = Vec::new();
        for tab in 0..n {
            s.menu.look.tab = tab;
            let v = menu_view(&s);
            assert_eq!(v.page, tab);
            assert_eq!(v.pages.len(), n);
            assert!(
                matches!(v.entries.first(), Some(Entry::Group(_))),
                "tab {tab} opens on a heading"
            );
            labels.extend(cards(&v).iter().map(|c| c.label.clone()));
        }
        for def in SETTINGS
            .iter()
            .filter(|d| matches!(d.page, Page::Picture | Page::Untested))
        {
            let label = menu::setting_label(def);
            let times = labels.iter().filter(|l| *l == label).count();
            assert_eq!(times, 1, "{}: {times} cards", def.key);
        }
    }

    #[test]
    fn a_card_shows_the_value_chosen_and_the_default_first() {
        let mut s = state(None);
        let o = s
            .opts
            .iter()
            .position(|o| o.def.key == "motion_blur")
            .expect("motion_blur");
        s.opts[o].wanted = Some(1);
        let at = look::tabs(&s)
            .iter()
            .position(|t| look::rows(t).contains(&Item::Opt(o)))
            .expect("its tab");
        s.menu.look.tab = at;
        let v = menu_view(&s);
        let label = menu::setting_label(s.opts[o].def);
        let card = cards(&v)
            .into_iter()
            .find(|c| c.label == label)
            .expect("its card");
        assert_eq!(
            card.chosen,
            Some(2),
            "values: the default, then the choices"
        );
        assert_eq!(card.values.len(), s.opts[o].def.choices.len() + 1);
        assert_eq!(card.default, Some(0));
        assert_eq!(card.shown, card.values[2]);
    }

    #[test]
    fn an_option_the_environment_fixes_only_tells() {
        let s = state(Some("resolution"));
        let o = s
            .opts
            .iter()
            .position(|o| o.def.key == "resolution")
            .expect("resolution");
        assert_eq!(mark_of(&s, Item::Opt(o)), Mark::Info);
        let free = s
            .opts
            .iter()
            .position(|o| o.def.key == "gamma")
            .expect("gamma");
        assert_ne!(mark_of(&s, Item::Opt(free)), Mark::Info);
        let v = menu_view(&s);
        let label = menu::setting_label(s.opts[o].def);
        let card = cards(&v)
            .into_iter()
            .find(|c| c.label == label)
            .expect("resolution is on the first tab");
        assert_eq!(card.mark, Mark::Info);
        assert_eq!(
            card.default, None,
            "a fixed value has no default to go back to"
        );
        assert!(card.disabled.iter().all(|&d| d), "dimmed");
    }

    #[test]
    fn the_picked_card_carries_the_help_and_the_detail() {
        let s = state(None);
        let v = menu_view(&s);
        let at = v.selected.expect("a card is picked");
        let Some(Entry::Setting(card)) = v.entries.get(at) else {
            panic!("the picked entry is a card")
        };
        let detail = v.detail.as_ref().expect("the detail panel");
        assert_eq!(detail.title, card.label);
        assert!(!detail.text.is_empty(), "the help is in the detail panel");
        assert!(
            cards(&v).iter().all(|c| c.help.is_empty()),
            "and not on the cards (their height would follow the cursor)"
        );
    }

    #[test]
    fn every_card_is_paired_with_its_own_row() {
        let mut s = state(Some("resolution"));
        for tab in 0..look::tabs(&s).len() {
            s.menu.look.tab = tab;
            let v = menu_view(&s);
            let rows = look::rows(&look::tabs(&s)[tab]);
            let cards = cards(&v);
            assert_eq!(cards.len(), rows.len(), "tab {tab}");
            for (card, &item) in cards.iter().zip(&rows) {
                assert_eq!(card.mark, mark_of(&s, item), "tab {tab}: {}", card.label);
                let default = matches!(item, Item::Opt(o) if s.opts[o].env.is_none()).then_some(0);
                assert_eq!(card.default, default, "tab {tab}: {}", card.label);
                if let Item::Opt(o) = item {
                    assert_eq!(card.label, menu::setting_label(s.opts[o].def), "tab {tab}");
                }
            }
        }
    }

    #[test]
    fn a_row_unused_with_these_settings_stays_editable() {
        // Without an upscaler the look dims the upscaler's mode, but it can
        // still be chosen ahead.
        let mut s = state(None);
        let o = s
            .opts
            .iter()
            .position(|o| o.def.key == "upscaler_mode")
            .expect("upscaler_mode");
        let at = look::tabs(&s)
            .iter()
            .position(|t| look::rows(t).contains(&Item::Opt(o)))
            .expect("its tab");
        s.menu.look.tab = at;
        let v = menu_view(&s);
        let label = menu::setting_label(s.opts[o].def);
        let card = cards(&v)
            .into_iter()
            .find(|c| c.label == label)
            .expect("its card");
        assert!(card.disabled.is_empty(), "not locked");
    }

    #[test]
    fn notes_split_into_status_lines() {
        let lines = status_of(
            &[
                "At the next start\tRuns now: 1080p".to_owned(),
                "\tplain help".to_owned(),
            ],
            Tone::Warn,
        );
        assert_eq!(
            lines,
            vec![
                ("At the next start".to_owned(), Tone::Warn),
                ("Runs now: 1080p".to_owned(), Tone::Info),
                ("plain help".to_owned(), Tone::Info),
            ]
        );
    }
}
