//! `leonida recommend`: the settings that work best on this PC
//! (`leonida_hle::settings::recommend`, `docs/recommended-settings.md`)
//! beside what is set now, printed as JSON for the launcher and the player.
//! It starts no game and writes nothing unless asked: `--apply` writes the
//! lines that would change something (and notes the answer `done`),
//! `--decline` only notes the answer `never`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use leonida_hle::settings::recommend::{self, Place, Report};

/// The title's folder of the data folder (its id in hex) holding
/// `settings.ini`: by the title's executable or folder (its
/// `MicrosoftGame.config` names the title), else the game folder's
/// (`LEONIDA_GAME_DIR`), else the one title folder there is.
fn settings_file(exe: Option<&Path>) -> Result<PathBuf> {
    let cfg = leonida_core::Config::load()?;
    let dir = match exe {
        Some(exe) if exe.is_dir() => Some(exe.to_owned()),
        Some(exe) => exe.parent().map(Path::to_owned),
        None => cfg.game_dir.clone(),
    };
    if let Some(dir) = dir.filter(|d| d.join("MicrosoftGame.config").is_file()) {
        return Ok(crate::run::settings_path(&cfg, &dir));
    }
    let titles: Vec<PathBuf> = std::fs::read_dir(&cfg.data_dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| is_title_folder(p))
                .collect()
        })
        .unwrap_or_default();
    match titles.as_slice() {
        [one] => Ok(one.join("settings.ini")),
        _ => anyhow::bail!(
            "no title found under {}: give the game's executable (`leonida recommend <game exe>`) or set LEONIDA_GAME_DIR",
            cfg.data_dir.display()
        ),
    }
}

/// A title's folder of the data folder: its id, eight hex digits.
fn is_title_folder(p: &Path) -> bool {
    p.is_dir()
        && p.file_name().is_some_and(|n| {
            n.len() == 8 && n.to_string_lossy().chars().all(|c| c.is_ascii_hexdigit())
        })
}

/// A new install's values: nothing set, the console Series X.
fn nothing_set(place: Place, key: &str) -> String {
    if place == Place::Menu && key == "console" {
        "series-x".to_owned()
    } else {
        String::new()
    }
}

pub fn run(
    exe: Option<&Path>,
    apply: bool,
    decline: bool,
    heap: Option<Option<u32>>,
) -> Result<()> {
    let hw = recommend::hardware();
    let optiscaler = crate::fgtools::optiscaler_generates(crate::fgtools::found());
    let proposal = recommend::propose(hw, heap, optiscaler);
    let settings = settings_file(exe);
    let path = settings.as_ref().ok();
    let lines = match path {
        Some(p) => recommend::compare(&proposal, &recommend::current_in_files(p)),
        None => recommend::compare(&proposal, &nothing_set),
    };
    let new_install = path.is_none_or(|p| !p.exists());
    let mut applied = None;
    if apply || decline {
        let p = settings.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
        if apply {
            applied = Some(
                recommend::apply_to_files(p, &lines)
                    .with_context(|| format!("writing {}", p.display()))?,
            );
        } else {
            recommend::decline_in_files(p)
                .with_context(|| format!("writing beside {}", p.display()))?;
        }
    }
    let answer = path.and_then(|p| recommend::answer_in_files(p));
    let report = Report {
        hw,
        proposal: &proposal,
        lines: &lines,
        settings: path.map(PathBuf::as_path),
        new_install,
        answer,
        applied,
    };
    print!("{}", recommend::json(&report));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_eight_hex_digits_name_a_title_folder() {
        let dir =
            std::env::temp_dir().join(format!("leonida-recommend-titles-{}", std::process::id()));
        for name in ["7952987A", "logs", "7952987", "7952987Z"] {
            std::fs::create_dir_all(dir.join(name)).expect("a scratch folder");
        }
        let found: Vec<String> = ["7952987A", "logs", "7952987", "7952987Z"]
            .into_iter()
            .filter(|n| is_title_folder(&dir.join(n)))
            .map(str::to_owned)
            .collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(found, ["7952987A"]);
    }

    #[test]
    fn a_new_install_has_nothing_set_but_series_x() {
        assert_eq!(nothing_set(Place::Menu, "console"), "series-x");
        assert_eq!(nothing_set(Place::Menu, "stream_budget"), "");
        assert_eq!(nothing_set(Place::Settings, "resolution"), "");
    }
}
