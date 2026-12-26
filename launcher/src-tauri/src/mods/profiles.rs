//! Mod profiles: which mods are on, under a name, apart from the graphics settings.
//! The active profile lives in the mods folder itself (what is on there); the others are kept beside the launcher's
//! config, in a file of their own. A journal is written before the first file moves, so a change that was cut short can
//! be put back.
//!
//! Adapted from a GPL-3.0-or-later launcher (docs/credits.md).

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    sync::LazyLock,
};

use anyhow::{Context, Result, ensure};
use regex::Regex;
use serde::{Deserialize, Serialize};

use super::switch::{Moves, RollbackFailed, all, apply, step};

const NAME: &str = "Choose a name of 1 to 40 characters.";
const DUPLICATE: &str = "There is already a profile of that name.";
const MISSING: &str = "That profile is no longer there. Refresh the list.";
const RECOVERY: &str = "The last change of profile stopped halfway: put it back first.";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Profiles {
    active: String,
    saved: BTreeMap<String, Selection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending: Option<Recovery>,
    // The active profile can still own choices for the mods folder of another leonida.exe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    detached: Option<Selection>,
}

impl Default for Profiles {
    fn default() -> Self {
        Self { active: "Default".into(), saved: BTreeMap::new(), pending: None, detached: None }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Selection {
    // A folder is a namespace. A newly installed mod belongs to the active
    // profile only. Unknown folders (e.g. a new leonida.exe) keep their own state.
    folders: BTreeMap<PathBuf, BTreeSet<String>>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum Action {
    Create(String),
    Select(String),
    Rename(String),
    Delete,
    Restore,
}

const FILE: &str = "mod-profiles.json";
const LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Recovery {
    outgoing: Selection,
    destinations: BTreeSet<PathBuf>,
}

/// What the page shows of them: the names, and whether a change was cut short.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Summary {
    pub active: String,
    pub saved: Vec<String>,
    pub pending: bool,
}

pub fn summary(base: &Path) -> Result<Summary> {
    let profiles = load(base)?;
    Ok(Summary {
        active: profiles.active,
        saved: profiles.saved.into_keys().collect(),
        pending: profiles.pending.is_some(),
    })
}

fn valid_name(name: &str) -> Result<()> {
    static VISIBLE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[^\s\p{Cc}\p{Cf}\p{Default_Ignorable_Code_Point}\u2800]").unwrap());
    ensure!(VISIBLE.is_match(name) && name.chars().count() <= 40 && !name.contains(char::is_control), NAME);
    Ok(())
}

fn load(base: &Path) -> Result<Profiles> {
    let mut bytes = Vec::new();
    match fs::File::open(base.join(FILE)) {
        Ok(file) => file.take(LIMIT + 1).read_to_end(&mut bytes)?,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Profiles::default()),
        Err(e) => return Err(e).context(FILE),
    };
    ensure!(bytes.len() as u64 <= LIMIT, "Oversized {FILE}");
    let profiles: Profiles = serde_json::from_slice(&bytes).context(FILE)?;
    let mut names = HashSet::new();
    for name in profiles.saved.keys().chain([&profiles.active]) {
        valid_name(name)?;
        ensure!(name.trim() == name && names.insert(name.to_lowercase()), NAME);
    }
    ensure!(profiles.active == "Default" || profiles.saved.contains_key("Default"), MISSING);
    Ok(profiles)
}

fn store(base: &Path, profiles: &Profiles) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(profiles)?;
    ensure!(bytes.len() as u64 <= LIMIT, "Could not save the profile.");
    crate::settings::atomic_write(&base.join(FILE), &bytes)
}

// Only build paths from the live, validated scan. Saved paths are lookup keys
// and never authorize a file operation.
// None means a fresh profile with every switch off.
fn plan(dir: &Path, target: Option<&Selection>) -> Result<(Selection, Moves)> {
    let mut current = Selection::default();
    let mut moves = Vec::new();
    let empty = BTreeSet::new();
    let saved = match target {
        None => Some(&empty),
        Some(profile) => profile.folders.get(dir),
    };
    let active = current.folders.entry(dir.to_owned()).or_default();
    for entry in all(dir)? {
        let key = entry.name.to_lowercase();
        let enable = saved.map_or(entry.enabled, |saved| saved.contains(&key));
        moves.extend(step(dir, &entry, enable)?);
        if entry.enabled {
            active.insert(key);
        }
    }
    Ok((current, moves))
}

/// Changes the profiles of the mods folder `dir`. `active` is the profile the window shows as the active one: an action
/// chosen on a list that is no longer true does nothing.
pub fn edit(base: &Path, dir: &Path, action: Action, active: &str) -> Result<()> {
    let mut previous = load(base)?;
    ensure!(previous.active == active, MISSING);
    if let Some(recovery) = previous.pending.take() {
        ensure!(matches!(action, Action::Restore), RECOVERY);
        // A journal can only narrow a fresh plan. Never rename a path from disk
        // directly, or touch new files installed since the interrupted switch.
        let (live, mut changes) = plan(dir, Some(&recovery.outgoing))?;
        // If the original folder is not the one there is now, keep the journal
        // and tell the player what to choose before retrying.
        for dir in recovery.outgoing.folders.keys() {
            ensure!(
                live.folders.contains_key(dir),
                "That change was made in {}: choose the leonida.exe of that folder again, then put it back.",
                dir.display()
            );
        }
        changes.retain(|(from, _)| recovery.destinations.contains(from));
        // Leave the journal in place on any failure, including another interruption.
        return apply(&changes, || store(base, &previous));
    }
    ensure!(!matches!(action, Action::Restore), MISSING);
    let mut profiles = previous.clone();
    let outgoing;
    let moves;
    let incoming;
    let deleting = matches!(action, Action::Delete);
    let creating = matches!(action, Action::Create(_));
    match action {
        Action::Create(name) | Action::Rename(name) => {
            let name = name.trim();
            valid_name(name)?;
            ensure!(creating || profiles.active != "Default", NAME);
            let key = name.to_lowercase();
            ensure!(
                key != "default"
                    && (!creating || profiles.active.to_lowercase() != key)
                    && !profiles.saved.keys().any(|n| n.to_lowercase() == key),
                DUPLICATE
            );
            if !creating {
                profiles.active = name.to_owned();
                return store(base, &profiles);
            }
            (outgoing, moves) = plan(dir, None)?;
            incoming = None;
            profiles.active = name.to_owned();
        }
        action => {
            let name = match action {
                Action::Select(name) => name,
                _ => "Default".to_owned(),
            };
            let target = profiles.saved.remove(&name).context(MISSING)?;
            (outgoing, moves) = plan(dir, Some(&target))?;
            profiles.active = name;
            incoming = Some(target);
        }
    }
    if !deleting {
        let mut saved = outgoing.clone();
        if let Some(detached) = profiles.detached.take() {
            for (dir, files) in detached.folders {
                saved.folders.entry(dir).or_insert(files);
            }
        }
        profiles.saved.insert(previous.active.clone(), saved);
    }
    profiles.detached = incoming.and_then(|mut selected| {
        selected.folders.retain(|dir, _| !outgoing.folders.contains_key(dir));
        (!selected.folders.is_empty()).then_some(selected)
    });
    // Atomically record the old state before the first rename. The final
    // replacement commits the switch and removes the journal in one write.
    previous.pending = Some(Recovery { outgoing, destinations: moves.iter().map(|(_, to)| to.clone()).collect() });
    store(base, &previous)?;
    if let Err(error) = apply(&moves, || store(base, &profiles)) {
        if !error.is::<RollbackFailed>() {
            previous.pending = None;
            store(base, &previous)?;
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::switch::{move_file, scan, set};
    use super::*;

    /// An action on the active profile, as the window sends it.
    fn act(base: &Path, dir: &Path, action: Action) -> Result<()> {
        edit(base, dir, action, &summary(base)?.active)
    }

    fn folder(base: &Path, name: &str, files: &[&str]) -> Result<PathBuf> {
        let dir = base.join(name);
        fs::create_dir_all(&dir)?;
        for file in files {
            fs::write(dir.join(file), b"live")?;
        }
        Ok(dir)
    }

    #[test]
    fn profiles_restore_the_choices_after_restart() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let base = temp.path();
        let dir = folder(base, "mods", &["test.dll", "extra.asi", "parked.dll.off"])?;
        act(base, &dir, Action::Create("Patrol".into()))?;
        assert!(scan(&dir)?.iter().all(|m| !m.enabled));
        assert!(dir.join("parked.dll.off").exists());
        set(&dir, &["extra.asi".into()], true)?;
        fs::write(dir.join("new.asi"), b"new")?;
        act(base, &dir, Action::Select("Default".into()))?;
        assert!(dir.join("test.dll").exists() && dir.join("extra.asi").exists());
        assert!(dir.join("new.asi.disabled").exists() && dir.join("parked.dll.off").exists());
        act(base, &dir, Action::Select("Patrol".into()))?;
        assert!(!dir.join("test.dll").exists() && dir.join("extra.asi").exists() && dir.join("new.asi").exists());
        act(base, &dir, Action::Create("Empty".into()))?;
        assert!(!dir.join("extra.asi").exists());
        act(base, &dir, Action::Select("Patrol".into()))?;
        assert!(dir.join("extra.asi").exists());
        act(base, &dir, Action::Delete)?;
        act(base, &dir, Action::Select("Empty".into()))?;
        act(base, &dir, Action::Delete)?;
        assert_eq!(summary(base)?, Summary { active: "Default".into(), saved: vec![], pending: false });
        assert!(dir.join("test.dll").exists());
        assert!(act(base, &dir, Action::Select("Patrol".into())).is_err());
        Ok(())
    }

    #[test]
    fn profile_conflicts_and_invalid_names_preserve_the_active_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let base = temp.path();
        let dir = folder(base, "mods", &["a.dll"])?;
        act(base, &dir, Action::Create("Free".into()))?;
        set(&dir, &["a.dll".into()], true)?;
        for (name, why) in [("default", DUPLICATE), (" FREE ", DUPLICATE), (" ", NAME), ("bad\nname", NAME), ("\u{200b}", NAME)] {
            assert_eq!(act(base, &dir, Action::Create(name.into())).unwrap_err().to_string(), why, "{name:?}");
        }
        act(base, &dir, Action::Rename("Patrol".into()))?;
        // An action chosen on a list that is no longer true.
        assert_eq!(edit(base, &dir, Action::Delete, "Free").unwrap_err().to_string(), MISSING);
        fs::write(dir.join("a.dll.disabled"), b"parked")?;
        assert!(act(base, &dir, Action::Select("Default".into())).is_err());
        assert_eq!(fs::read(dir.join("a.dll"))?, b"live");
        assert_eq!(summary(base)?, Summary { active: "Patrol".into(), saved: vec!["Default".into()], pending: false });
        Ok(())
    }

    #[test]
    fn interrupted_switch_requires_explicit_recovery_after_first_or_last_move() -> Result<()> {
        for count in [1, 2] {
            let temp = tempfile::tempdir()?;
            let base = temp.path();
            let dir = folder(base, "mods", &["one.dll", "two.asi"])?;
            let (outgoing, moves) = plan(&dir, None)?;
            assert_eq!(moves.len(), 2);
            let destinations = moves.iter().map(|(_, to)| to.clone()).collect();
            store(base, &Profiles { pending: Some(Recovery { outgoing, destinations }), ..Default::default() })?;
            for (from, to) in moves.iter().take(count) {
                move_file(from, to)?;
            }
            fs::write(dir.join("new.dll"), b"later")?;
            assert_eq!(act(base, &dir, Action::Create("New".into())).unwrap_err().to_string(), RECOVERY);
            assert!(summary(base)?.pending);

            // Another leonida.exe is chosen meanwhile: its mods are left alone.
            let other = folder(base, "other", &["one.dll"])?;
            let journal = fs::read(base.join(FILE))?;
            let error = act(base, &other, Action::Restore).unwrap_err();
            assert!(error.to_string().contains(dir.to_str().unwrap()));
            assert_eq!(fs::read(base.join(FILE))?, journal);

            act(base, &dir, Action::Restore)?;
            assert!(!summary(base)?.pending);
            for (from, _) in moves {
                assert_eq!(fs::read(from)?, b"live");
            }
            assert_eq!(fs::read(dir.join("new.dll"))?, b"later");
        }
        Ok(())
    }

    #[test]
    fn invalid_sidecar_is_never_reset_by_an_edit() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = folder(temp.path(), "mods", &["one.dll"])?;
        let path = temp.path().join(FILE);
        for data in [r#"{"active":"Lost","saved":{}}"#, r#"{"active":"Default","saved":{"default":{"folders":{}}}}"#, "{"] {
            fs::write(&path, data)?;
            assert!(edit(temp.path(), &dir, Action::Create("New".into()), "Default").is_err());
            assert_eq!(fs::read_to_string(&path)?, data);
        }
        Ok(())
    }

    #[test]
    fn changing_folders_preserves_detached_choices_and_leaves_unknown_files_alone() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let base = temp.path();
        let first = folder(base, "first", &["same.dll"])?;
        let second = folder(base, "second", &["same.dll"])?;
        act(base, &first, Action::Create("Other".into()))?;
        assert!(!first.join("same.dll").exists());
        act(base, &second, Action::Select("Default".into()))?;
        assert!(second.join("same.dll").exists());
        act(base, &second, Action::Select("Other".into()))?;
        act(base, &first, Action::Select("Default".into()))?;
        assert!(first.join("same.dll").exists() && second.join("same.dll").exists());
        Ok(())
    }
}
