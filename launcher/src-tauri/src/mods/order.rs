//! The order the game loads the mods folder's files in: [`FILE`], in the mods folder itself, which both engines read (`apps/leonida/src/mod_files.rs`,
//! `in_order`). A file it does not list loads behind those it does, by name; without it, all of them load by name.
//!
//! Not ordered: the files that go by the name of a library of Windows' (they load before the game is in memory), and those another mod loads.

use std::{collections::HashSet, fs, path::Path};

use anyhow::{Context, Result, ensure};
use serde::Serialize;

use super::{
    switch::{self, Item},
    title_of,
};

pub const FILE: &str = "mods-order.txt";
/// As the engines read it: a longer one is none.
const MOST: u64 = 64 * 1024;
const HEAD: &str = "# The order the game loads these mods in, one file to a line. The others load after them, by name.";

/// What loads the `.asi` files beside it itself (`ASI_HOSTS` of the engines).
const HOST: &str = "vicehook.dll";
/// Loaded before the game is in memory (`stands_in` of the engines).
const FIRST: &[&str] = &[
    "d3d11", "d3d12", "d3d9", "dinput8", "dsound", "dxgi", "mfgunlocker", "nvngx", "nvngx_dlss", "nvngx_dlssd", "nvngx_dlssg", "version", "winhttp",
    "winmm", "xinput1_1", "xinput1_2", "xinput1_3", "xinput1_4", "xinput9_1_0", "xinputuap",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    /// The file.
    pub name: String,
    /// The mod's name.
    pub title: String,
    pub on: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Hosted {
    pub title: String,
    /// The file of the mod that loads it.
    pub host: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Order {
    /// Those the player may order, as the game loads them.
    pub rows: Vec<Row>,
    /// They load before the game itself, whatever the order.
    pub first: Vec<Row>,
    pub hosted: Vec<Hosted>,
    /// The player made an order; otherwise it is by name.
    pub own: bool,
}

fn lines(dir: &Path) -> Vec<String> {
    let path = dir.join(FILE);
    let text = fs::metadata(&path).ok().filter(|meta| meta.is_file() && meta.len() <= MOST).and_then(|_| fs::read(&path).ok());
    let text = text.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
    text.trim_start_matches('\u{feff}').lines().map(|line| line.trim().to_owned()).collect()
}

fn listed(dir: &Path) -> Vec<String> {
    lines(dir).into_iter().filter(|line| !line.is_empty() && !line.starts_with('#')).collect()
}

fn goes_first(name: &str) -> bool {
    name.to_ascii_lowercase().strip_suffix(".dll").is_some_and(|stem| FIRST.contains(&stem))
}

/// The files that can be ordered, those that load first, and those the host loads, each in the order of their names.
fn sorted_out(dir: &Path) -> Result<[Vec<Item>; 3]> {
    let mut items = switch::scan(dir)?;
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let host_is_on = items.iter().any(|item| item.enabled && item.name.eq_ignore_ascii_case(HOST));
    let (mut rows, mut first, mut hosted) = (Vec::new(), Vec::new(), Vec::new());
    for item in items {
        if goes_first(&item.name) {
            first.push(item);
        } else if host_is_on && item.name.to_ascii_lowercase().ends_with(".asi") {
            hosted.push(item);
        } else {
            rows.push(item);
        }
    }
    Ok([rows, first, hosted])
}

pub fn summary(dir: &Path) -> Result<Order> {
    let order: Vec<String> = listed(dir).iter().map(|name| name.to_ascii_lowercase()).collect();
    let [mut rows, first, hosted] = sorted_out(dir)?;
    let place = |name: &str| order.iter().position(|listed| *listed == name.to_ascii_lowercase()).unwrap_or(usize::MAX);
    rows.sort_by_key(|item| place(&item.name));
    let row = |item: Item| Row { title: title_of(dir, &item.name), name: item.name, on: item.enabled };
    let host = hosted.into_iter().map(|item| Hosted { title: title_of(dir, &item.name), host: "ViceHook.dll".into() });
    let in_folders = switch::all(dir)?.into_iter().filter(|item| switch::of_vise(&item.name) && !item.name.eq_ignore_ascii_case(switch::VISE_CORE));
    let vise = in_folders.map(|item| Hosted { title: title_of(dir, &item.name), host: "VISE".into() });
    Ok(Order { rows: rows.into_iter().map(row).collect(), first: first.into_iter().map(row).collect(), hosted: host.chain(vise).collect(), own: !order.is_empty() })
}

/// Makes `names` the order: exactly the files that can be ordered now. What the file says above its first name stays.
pub fn save(dir: &Path, names: &[String]) -> Result<()> {
    let small = |names: &mut dyn Iterator<Item = &String>| names.map(|name| name.to_lowercase()).collect::<HashSet<_>>();
    let [rows, ..] = sorted_out(dir)?;
    let there = small(&mut rows.iter().map(|item| &item.name));
    ensure!(there.len() == names.len() && there == small(&mut names.iter()), "[mod-since] The mods folder is no longer as the page shows it");
    let mut text: Vec<String> = lines(dir).into_iter().take_while(|line| line.starts_with('#')).collect();
    if text.is_empty() {
        text.push(HEAD.into());
    }
    text.extend(names.iter().cloned());
    let text = text.join("\r\n") + "\r\n";
    ensure!(text.len() as u64 <= MOST, "The order is too long");
    crate::settings::atomic_write(&dir.join(FILE), text.as_bytes())
}

/// By name again.
pub fn reset(dir: &Path) -> Result<()> {
    match fs::remove_file(dir.join(FILE)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error).context("Removing the load order"),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(files: &[&str]) -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        files.iter().for_each(|name| fs::write(temp.path().join(name), b"x").unwrap());
        temp
    }

    fn rows(dir: &Path) -> Vec<String> {
        summary(dir).unwrap().rows.into_iter().map(|row| row.name).collect()
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_order_is_by_name_until_the_player_makes_one_and_a_new_mod_goes_behind() {
        let temp = folder(&["b.dll", "a.asi", "c.dll.disabled", "dxgi.dll", "readme.txt"]);
        let dir = temp.path();
        assert_eq!(rows(dir), ["a.asi", "b.dll", "c.dll"]);
        let before = summary(dir).unwrap();
        assert!(!before.own && before.first.len() == 1 && !before.rows[2].on);
        save(dir, &names(&["c.dll", "b.dll", "a.asi"])).unwrap();
        fs::write(dir.join("aa.dll"), b"x").unwrap();
        assert_eq!(rows(dir), ["c.dll", "b.dll", "a.asi", "aa.dll"]);
        assert!(summary(dir).unwrap().own);
        reset(dir).unwrap();
        reset(dir).unwrap();
        assert_eq!(rows(dir), ["a.asi", "aa.dll", "b.dll", "c.dll"]);
    }

    #[test]
    fn an_order_of_other_files_than_those_there_is_refused() {
        let temp = folder(&["a.dll", "b.dll", "dxgi.dll"]);
        for wrong in [&["a.dll"][..], &["a.dll", "a.dll"], &["a.dll", "../b.dll"], &["a.dll", "b.dll", "dxgi.dll"]] {
            assert!(save(temp.path(), &names(wrong)).unwrap_err().to_string().starts_with("[mod-since]"), "{wrong:?}");
        }
        assert!(!temp.path().join(FILE).exists());
    }

    #[test]
    fn the_file_is_read_as_a_player_writes_it_and_keeps_what_it_says_above() {
        let temp = folder(&["a.dll", "B.dll"]);
        let path = temp.path().join(FILE);
        fs::write(&path, "\u{feff}# mine\r\n# too\n\n  b.DLL \ngone.dll\n").unwrap();
        assert_eq!(rows(temp.path()), ["B.dll", "a.dll"]);
        save(temp.path(), &names(&["a.dll", "B.dll"])).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "# mine\r\n# too\r\na.dll\r\nB.dll\r\n");
    }

    #[test]
    fn what_a_host_loads_is_said_and_not_ordered() {
        let temp = folder(&["ViceHook.dll", "a.asi", "b.dll"]);
        let order = summary(temp.path()).unwrap();
        assert_eq!(order.hosted, [Hosted { title: title_of(temp.path(), "a.asi"), host: "ViceHook.dll".into() }]);
        assert_eq!(rows(temp.path()), ["ViceHook.dll", "b.dll"]);
        switch::set(temp.path(), &names(&["ViceHook.dll"]), false).unwrap();
        assert_eq!(rows(temp.path()), ["ViceHook.dll", "a.asi", "b.dll"], "without its host the game loads it");
    }

    /// The engines decide: these lists are theirs.
    #[test]
    fn the_lists_are_those_of_the_engines() {
        let engines = include_str!("../../../../apps/leonida/src/mod_files.rs");
        let names = engines.split_once("const NAMES: &[&str] = &[").unwrap().1.split_once("];").unwrap().0;
        let names: Vec<&str> = names.split('"').skip(1).step_by(2).collect();
        assert_eq!(names, FIRST);
        assert!(engines.contains(&format!("const ASI_HOSTS: &[&str] = &[\"{HOST}\"];")));
        assert!(engines.contains(&format!("const ORDER: &str = \"{FILE}\";")));
    }
}
