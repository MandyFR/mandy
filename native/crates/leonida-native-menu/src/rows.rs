//! The pages and their rows: the usual engine's, whatever this one does with them, and the few only this one has (`usual::ADDED`).
use std::collections::BTreeSet;

use leonida_game::settings::{self as usual_settings, OnMac, Page, SETTINGS};

use crate::does::{self, Does};
use crate::usual::{ADDED, CONTROLS, FOLDS, IN_CONSOLE_ROW, LAYOUT, STARTS, UNTESTED, untested_tab};

/// A row that is neither an option, a start option, a key nor one that opens others.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Own {
    Look,
    Compare,
    LookReset,
    Console,
    See,
    MenuSize,
    MenuOpacity,
    Heap,
    Export,
    Import,
    Recommend,
    Restart,
    KeyboardDriving,
    Layout,
    KeyReset,
    OtherKeys,
    /// All of the online page: its rows are the session's own (`leonida-native-online`), which stand there in the place of this one.
    Online,
}

/// Each as the pages name it, with the key of its name and of what it does.
const OWN: [(&str, Own, &str, &str); 16] = [
    ("*look", Own::Look, "look.style.label", "look.style.about"),
    ("*compare", Own::Compare, "look.compare.label", "look.compare.about"),
    ("*look_reset", Own::LookReset, "look.style_reset.label", "look.style_reset.about"),
    ("*console", Own::Console, "look.console.label", "look.console.about_x"),
    ("*see", Own::See, "look.see.label", "look.see.about"),
    ("*menu_size", Own::MenuSize, "look.menu_size.label", "look.menu_size.about"),
    ("*menu_opacity", Own::MenuOpacity, "look.menu_opacity.label", "look.menu_opacity.about"),
    ("*heap", Own::Heap, "look.heap.label", "look.heap.about"),
    ("*export", Own::Export, "look.share.export.label", "look.share.export.about"),
    ("*import", Own::Import, "look.share.import.label", "look.share.import.about"),
    ("*recommend", Own::Recommend, "recommend.row.label", "recommend.row.about"),
    ("*restart", Own::Restart, "look.restart.label", "look.restart.about"),
    ("*keyboard_driving", Own::KeyboardDriving, "controls.keyboard_driving.label", "controls.about.keyboard_driving"),
    ("*layout", Own::Layout, "look.layout.label", "look.layout.about"),
    ("*key_reset", Own::KeyReset, "look.key_reset.label", "look.key_reset.about"),
    ("*other_keys", Own::OtherKeys, "look.other_keys.label", "look.other_keys.about"),
];

impl Own {
    /// The keys of its name and of what it does.
    pub(crate) fn texts(self) -> (&'static str, &'static str) {
        OWN.iter().find(|o| o.1 == self).map_or(("online.tab", "online.home.text"), |o| (o.2, o.3))
    }

    pub(crate) fn does(self) -> Does {
        match self {
            Own::Look | Own::Compare | Own::LookReset | Own::Console | Own::See | Own::MenuSize | Own::MenuOpacity | Own::Export | Own::Import | Own::Recommend | Own::Restart | Own::Online => Does::Kept,
            Own::KeyboardDriving | Own::Layout | Own::KeyReset => Does::Keys,
            _ => Does::Nothing,
        }
    }
}

/// A row of a page.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Item {
    /// By its place among the options.
    Opt(usize),
    /// By its place among the start options.
    Start(usize),
    /// By its place among the controls.
    Bind(usize),
    /// Shows the rows it keeps, or puts them away.
    Fold(usize),
    Own(Own),
}

impl Item {
    /// The row a key of the pages stands for; none where there is no such row.
    pub(crate) fn of(key: &str) -> Option<Item> {
        if let Some(key) = key.strip_prefix('=') {
            return CONTROLS.iter().position(|m| m.key == key).map(Item::Bind);
        }
        if let Some(key) = key.strip_prefix('+') {
            return STARTS.iter().position(|s| s.key == key).map(Item::Start);
        }
        if let Some(name) = key.strip_prefix('>') {
            return FOLDS.iter().position(|f| f.0 == name).map(Item::Fold);
        }
        if let Some(own) = OWN.iter().find(|o| o.0 == key) {
            return Some(Item::Own(own.1));
        }
        SETTINGS.iter().position(|def| def.key == key).map(Item::Opt)
    }

    /// What comes of it here. A row that opens others does what they do: nothing where all of them do nothing.
    pub(crate) fn does(self) -> Does {
        match self {
            Item::Opt(o) => does::of_option(SETTINGS[o].key),
            Item::Start(i) => does::of_start(STARTS[i].key).0,
            Item::Bind(c) => does::of_control(CONTROLS[c].key),
            Item::Fold(fold) => {
                let mut kept = kept_by(fold).into_iter();
                if kept.any(|item| !matches!(item.does(), Does::Nothing)) { Does::Kept } else { Does::Nothing }
            }
            Item::Own(own) => own.does(),
        }
    }

    /// This engine has something for it.
    pub(crate) fn is_there(self) -> bool {
        !matches!(self.does(), Does::Nothing)
    }
}

pub(crate) struct Section {
    /// The key of its heading; empty: none.
    pub(crate) title: &'static str,
    pub(crate) items: Vec<Item>,
}

pub(crate) struct Tab {
    pub(crate) name: &'static str,
    pub(crate) sections: Vec<Section>,
}

impl Tab {
    pub(crate) fn rows(&self) -> Vec<Item> {
        self.sections.iter().flat_map(|s| s.items.iter().copied()).collect()
    }
}

/// The options no page names, tested or not.
fn left_over(untested: bool) -> impl Iterator<Item = usize> {
    let named = |key: &str| {
        let by_page = LAYOUT.iter().flat_map(|(_, sections)| *sections).flat_map(|(_, keys)| *keys);
        by_page.chain(FOLDS.iter().flat_map(|f| f.2)).any(|k| *k == key)
    };
    SETTINGS.iter().enumerate().filter(move |(_, def)| !named(def.key) && def.key != IN_CONSOLE_ROW && (def.page == Page::Untested) == untested).map(|(o, _)| o)
}

/// The rows a row that opens others keeps.
pub(crate) fn kept_by(fold: usize) -> Vec<Item> {
    let (name, _, keys) = FOLDS[fold];
    let of_untested = left_over(true).filter(|&o| UNTESTED[untested_tab(SETTINGS[o].key)] == name).map(Item::Opt);
    keys.iter().filter_map(|key| Item::of(key)).chain(of_untested).collect()
}

/// The start options a Mac has nothing for: NVIDIA's own (the models of its files, who shows the pictures they generate, and path tracing, made for its cards
/// and never tried on a Mac's), and the part of an AMD or Intel processor the game is kept to.
const OF_A_PC: [&str; 6] = ["dlss_preset", "rr_preset", "fg_backend", "mfg_unlocker", "path_tracing", "cores"];

/// Whether a Mac has the row: not one for NVIDIA's cards alone, nor one this engine has nothing for, as no other engine runs there. (A row that opens others is
/// there with one of them.)
pub(crate) fn on_a_mac(item: Item) -> bool {
    match item {
        Item::Opt(o) if usual_settings::on_a_mac(SETTINGS[o].key) == OnMac::Nothing => false,
        Item::Start(i) if OF_A_PC.contains(&STARTS[i].key) => false,
        _ => item.is_there(),
    }
}

/// The pages, with the rows of what is `open` under what opens them. `hidden`: a row is not there as the others stand. What this engine has nothing for
/// has none either: a row nobody can change says nothing.
pub(crate) fn tabs(open: &BTreeSet<usize>, hidden: impl Fn(Item) -> bool) -> Vec<Tab> {
    let shown = |item: &Item| item.is_there() && (matches!(item, Item::Fold(_)) || !hidden(*item));
    let mut tabs: Vec<Tab> = Vec::with_capacity(LAYOUT.len() + 1);
    for (name, sections) in LAYOUT {
        let of = |(title, keys): &(&'static str, &[&str])| {
            let mut items = Vec::with_capacity(keys.len());
            let added = ADDED.iter().filter(|(page, section, _)| page == name && section == title).map(|(.., key)| key);
            for item in keys.iter().chain(added).filter_map(|key| Item::of(key)).filter(shown) {
                let Item::Fold(fold) = item else {
                    items.push(item);
                    continue;
                };
                let kept: Vec<Item> = kept_by(fold).into_iter().filter(shown).collect();
                if !kept.is_empty() {
                    items.push(item);
                    items.extend(kept.into_iter().filter(|_| open.contains(&fold)));
                }
            }
            Section { title, items }
        };
        tabs.push(Tab { name, sections: sections.iter().map(of).collect() });
    }
    if let Some(last) = tabs.last_mut() {
        last.sections.push(Section { title: "look.section.other", items: left_over(false).map(Item::Opt).filter(shown).collect() });
    }
    // (Online play stands before the last page; `LEONIDA_ONLINE=0` takes it away.)
    if leonida_core::switch::on_by_default("LEONIDA_ONLINE") {
        let online = Tab { name: "online.tab", sections: vec![Section { title: "", items: vec![Item::Own(Own::Online)] }] };
        tabs.insert(tabs.len().saturating_sub(1), online);
    }
    tabs.iter_mut().for_each(|t| t.sections.retain(|s| !s.items.is_empty()));
    tabs
}

/// Every row there is, those too that another keeps.
pub(crate) fn every_row(tab: &Tab) -> Vec<Item> {
    let mut all = tab.rows();
    for item in all.clone() {
        if let Item::Fold(fold) = item {
            all.extend(kept_by(fold).into_iter().filter(|item| item.is_there() && !tab.rows().contains(item)));
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Tab> {
        tabs(&(0..FOLDS.len()).collect(), |_| false)
    }

    #[test]
    fn every_option_has_one_row_and_the_pages_are_the_usual_ones() {
        let rows: Vec<Item> = all().iter().flat_map(Tab::rows).collect();
        for (o, def) in SETTINGS.iter().enumerate() {
            let n = rows.iter().filter(|r| **r == Item::Opt(o)).count();
            assert_eq!(n, usize::from(def.key != IN_CONSOLE_ROW && Item::Opt(o).is_there()), "{}", def.key);
        }
        for (i, start) in STARTS.iter().enumerate() {
            assert!(rows.contains(&Item::Start(i)), "{}", start.key);
        }
        for (c, control) in CONTROLS.iter().enumerate() {
            assert_eq!(rows.contains(&Item::Bind(c)), !matches!(control.key, "left_stick_drag_"), "{}", control.key);
        }
        let names: Vec<_> = all().iter().map(|t| t.name).collect();
        let usual: Vec<_> = LAYOUT.iter().map(|(name, _)| *name).collect();
        assert_eq!(names.len(), usual.len() + 1);
        assert_eq!((&names[..usual.len() - 1], names.last()), (&usual[..usual.len() - 1], usual.last()));
    }

    #[test]
    fn a_page_names_no_row_that_is_not_there() {
        let keys = LAYOUT.iter().flat_map(|(_, sections)| *sections).flat_map(|(_, keys)| *keys).chain(FOLDS.iter().flat_map(|f| f.2)).chain(ADDED.iter().map(|(.., key)| key));
        let unknown: Vec<_> = keys.filter(|key| Item::of(key).is_none()).collect();
        assert!(unknown.is_empty(), "{unknown:?}");
    }

    #[test]
    fn what_is_shut_keeps_its_rows() {
        let shut = tabs(&BTreeSet::new(), |_| false);
        let (few, many) = (shut.iter().map(|t| t.rows().len()).sum::<usize>(), all().iter().map(|t| t.rows().len()).sum::<usize>());
        assert!(few + 100 < many, "{few} of {many}");
        assert!(shut.iter().zip(all()).all(|(shut, open)| every_row(shut).len() == open.rows().len()));
    }
}
