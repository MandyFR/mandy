use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::Path,
};

use anyhow::{Context, Result, ensure};
use serde::Serialize;

#[allow(dead_code)]
#[path = "../../../crates/leonida-game/src/settings.rs"]
mod title;
pub use title::{Page, SETTINGS};

pub type Values = BTreeMap<String, String>;
pub const DEFAULT: &str = "default";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Definition {
    key: &'static str,
    label: &'static str,
    description: &'static str,
    choices: Vec<&'static str>,
    default_detail: Option<&'static str>,
    advanced: bool,
    launch_only: bool,
}

/// The `settings.ini` key of DLSS 5 (Neural Rendering), `off` or `on` (the game's default, off). The game's F1 menu
/// writes it while it runs; SETTINGS › Upscaling shows the same switch (`DlssNrSection.svelte`), so the two agree.
pub const NEURAL_RENDERING: &str = "neural_rendering";

/// One `settings.ini` key the launcher reads and writes: the game's definition ([`SETTINGS`]) or one of [`OWN`].
#[derive(Clone, Copy)]
struct Key {
    key: &'static str,
    page: Page,
    label: &'static str,
    choices: &'static [title::Choice],
    /// Its launcher row is a launch option of the launcher's config (`launch.resolution`, `Setting::at_launch`), and
    /// `settings.ini` keeps it too, the one place the game's F1 menu and the launcher both read and write: an explicit
    /// `default` stays written (read back as `default`), so a file without the line is one no side wrote it in yet.
    at_launch: bool,
}

impl From<&title::Setting> for Key {
    fn from(def: &title::Setting) -> Self {
        Key {
            key: def.key,
            page: def.page,
            label: def.label,
            choices: def.choices,
            at_launch: def.at_launch(),
        }
    }
}

/// The keys the launcher has a control for that the game's `settings.rs` of this tree may not define yet; the game's own
/// definition wins as soon as it has one. Not sent with [`definitions`]: their rows are the launcher's own.
const OWN: &[Key] = &[Key {
    key: NEURAL_RENDERING,
    page: Page::Picture,
    label: "Neural rendering (DLSS 5)",
    choices: &[
        title::Choice { text: "off", value: 0.0 },
        title::Choice { text: "on", value: 1.0 },
    ],
    at_launch: false,
}];

/// Every key the launcher reads and writes: the game's, then those of [`OWN`] the game does not define.
fn keys() -> impl Iterator<Item = Key> {
    SETTINGS.iter().map(Key::from).chain(
        OWN.iter()
            .copied()
            .filter(|own| SETTINGS.iter().all(|def| def.key != own.key)),
    )
}

pub fn definitions() -> Vec<Definition> {
    SETTINGS
        .iter()
        .map(|def| Definition {
            key: def.key,
            label: def.label,
            description: def.about,
            choices: def.choices.iter().map(|choice| choice.text).collect(),
            default_detail: def.target.layer_default(),
            advanced: def.page == Page::Untested,
            launch_only: def.at_launch(),
        })
        .collect()
}

fn entry(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.starts_with([';', '#', '[']) {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    Some((key.trim(), value.split([';', '#']).next()?.trim()))
}

fn parse_value(def: &Key, value: &str) -> Option<&'static str> {
    if value.eq_ignore_ascii_case(DEFAULT) {
        return Some(DEFAULT);
    }
    // The output size's shorthands, as the game reads them (`leonida_hle::settings::output_size_alias`).
    let value = match value.to_ascii_lowercase().as_str() {
        "4k" | "2160p" if def.at_launch => "3840x2160",
        "1440p" if def.at_launch => "2560x1440",
        "1080p" if def.at_launch => "1920x1080",
        "936p" if def.at_launch => "1664x936",
        "720p" if def.at_launch => "1280x720",
        _ => value,
    };
    def.choices
        .iter()
        .find(|choice| choice.text.eq_ignore_ascii_case(value))
        .or_else(|| {
            let number = value.parse::<f64>().ok()?;
            def.choices
                .iter()
                .find(|choice| (choice.value - number).abs() < 1e-4)
        })
        .map(|choice| choice.text)
}

fn parse(text: &str) -> Values {
    let mut values = Values::new();
    for (key, value) in text
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(entry)
    {
        if let Some(def) = keys().find(|def| def.key == key)
            && let Some(value) = parse_value(&def, value)
        {
            if value == DEFAULT && !def.at_launch {
                values.remove(key);
            } else {
                values.insert(key.into(), value.into());
            }
        }
    }
    values
}

pub fn read_optional(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error).with_context(|| format!("Reading {}", path.display())),
    }
}

/// `bytes` without a leading UTF-8 BOM, which an editor may put at the start of a file it saves ("UTF-8 with BOM"): a
/// JSON reader takes it for a value it does not expect. The launcher never writes one.
pub fn without_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .context("Destination has no parent directory")?;
    fs::create_dir_all(parent).with_context(|| format!("Creating {}", parent.display()))?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    file.persist(path)
        .with_context(|| format!("Replacing {}", path.display()))?;
    Ok(())
}

pub fn path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("7952987A").join("settings.ini")
}

pub fn load(data_dir: &Path) -> Result<Values> {
    Ok(parse(&read_optional(&path(data_dir))?))
}

fn comment_only(line: &str) -> Option<String> {
    let (_, value) = line.split_once('=')?;
    let i = value.find([';', '#'])?;
    let leading = &line[..line.len() - line.trim_start().len()];
    Some(format!("{leading}{}", &value[i..]))
}

fn rewrite(text: &str, changes: &Values) -> Result<String> {
    let defs: HashMap<_, _> = keys().map(|def| (def.key, def)).collect();
    for (key, value) in changes {
        let def = defs
            .get(key.as_str())
            .with_context(|| format!("Unknown setting {key}"))?;
        ensure!(
            value == DEFAULT || def.choices.iter().any(|choice| choice.text == value),
            "Invalid value for {}",
            def.label
        );
    }

    let (bom, source) = text
        .strip_prefix('\u{feff}')
        .map_or(("", text), |source| ("\u{feff}", source));
    let newline = if source.contains("\r\n") || source.is_empty() {
        "\r\n"
    } else {
        "\n"
    };
    let lines: Vec<_> = source.lines().collect();
    let last: HashMap<_, _> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, line)| entry(line).map(|(key, _)| (key, i)))
        .collect();
    let mut explicit_defaults = HashSet::new();
    for (key, value) in lines.iter().filter_map(|line| entry(line)) {
        if let Some(def) = defs.get(key)
            && let Some(value) = parse_value(def, value)
        {
            if value == DEFAULT {
                explicit_defaults.insert(key);
            } else {
                explicit_defaults.remove(key);
            }
        }
    }
    let mut written = HashSet::new();
    let mut out = Vec::with_capacity(lines.len() + changes.len());
    for (i, line) in lines.into_iter().enumerate() {
        let Some((key, value)) = entry(line) else {
            out.push(line.to_owned());
            continue;
        };
        let Some(def) = defs.get(key) else {
            out.push(line.to_owned());
            continue;
        };

        if let Some(new) = changes.get(key) {
            if (new != DEFAULT || def.at_launch) && last.get(key) == Some(&i) {
                let (prefix, value) = line.split_once('=').unwrap();
                let after_indent = value.trim_start();
                let whitespace = &value[..value.len() - after_indent.len()];
                let suffix = after_indent.find([';', '#']).map_or("", |pos| {
                    let start = after_indent[..pos].trim_end().len();
                    &after_indent[start..]
                });
                let suffix = if suffix.starts_with([';', '#']) {
                    format!(" {suffix}")
                } else {
                    suffix.to_owned()
                };
                out.push(format!("{prefix}={whitespace}{new}{suffix}"));
                written.insert(key);
            } else if let Some(comment) = comment_only(line) {
                out.push(comment);
            }
        } else if !def.at_launch && (explicit_defaults.contains(key) || value.eq_ignore_ascii_case(DEFAULT)) {
            if let Some(comment) = comment_only(line) {
                out.push(comment);
            }
        } else {
            out.push(line.to_owned());
        }
    }

    for (page, section) in [(Page::Picture, "picture"), (Page::Untested, "untested")] {
        let additions: Vec<_> = keys()
            .filter_map(|def| {
                let value = changes.get(def.key)?;
                (def.page == page && (value != DEFAULT || def.at_launch) && !written.contains(def.key))
                    .then(|| format!("{} = {value}", def.key))
            })
            .collect();
        if additions.is_empty() {
            continue;
        }
        let header = format!("[{section}]");
        if let Some(start) = out
            .iter()
            .rposition(|line| line.trim().eq_ignore_ascii_case(&header))
        {
            let end = out[start + 1..]
                .iter()
                .position(|line| line.trim_start().starts_with('['))
                .map_or(out.len(), |next| start + 1 + next);
            let after = (start + 1..end)
                .rev()
                .find(|i| entry(&out[*i]).is_some())
                .unwrap_or(start);
            out.splice(after + 1..after + 1, additions);
        } else {
            if out.last().is_some_and(|line| !line.is_empty()) {
                out.push(String::new());
            }
            out.push(header);
            out.extend(additions);
        }
    }

    if out.is_empty() {
        return Ok(bom.to_owned());
    }
    Ok(format!("{bom}{}{newline}", out.join(newline)))
}

pub fn save(data_dir: &Path, changes: &Values) -> Result<Values> {
    let path = path(data_dir);
    let before = read_optional(&path)?;
    let after = rewrite(&before, changes)?;
    if before != after || !path.exists() {
        atomic_write(&path, after.as_bytes())?;
    }
    Ok(parse(&after))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_preserves_comments_sections_and_f10_edits() {
        let temp = tempfile::tempdir().unwrap();
        let original = concat!(
            "\u{feff}; header\r\n[picture]\r\n",
            "frame_rate = 40 ; cap\r\n",
            "frame_rate = 60 # active\r\n",
            "resolution = 1280x720 ; launch only\r\n",
            "taa = default ; existing note\r\n",
            "upscaler_mode = 0.5\r\n",
            "newer_key = setting\r\n",
            "[untested]\r\n",
            "water_quality = high\r\n",
        );
        atomic_write(&path(temp.path()), original.as_bytes()).unwrap();
        assert_eq!(load(temp.path()).unwrap()["upscaler_mode"], "performance");
        let edits = Values::from([
            ("frame_rate".into(), "30".into()),
            ("motion_blur".into(), "off".into()),
            ("vehicle_hd_count".into(), "4".into()),
        ]);
        let loaded = save(temp.path(), &edits).unwrap();
        let updated = fs::read_to_string(path(temp.path())).unwrap();
        assert!(updated.starts_with("\u{feff}; header\r\n[picture]"));
        for comment in ["; cap", "# active", "; launch only", "; existing note"] {
            assert!(updated.contains(comment));
        }
        assert!(updated.contains("newer_key = setting"));
        assert_eq!(loaded["water_quality"], "high");
        assert_eq!(loaded["frame_rate"], "30");
        assert_eq!(loaded, load(temp.path()).unwrap());
        // The output size the game's F1 menu wrote stays, with its comment, and is read.
        assert!(updated.contains("resolution = 1280x720 ; launch only"), "{updated:?}");
        assert_eq!(loaded["resolution"], "1280x720");
        assert!(!updated.contains(" = default"));
        assert_eq!(rewrite(&updated, &edits).unwrap(), updated);
    }

    #[test]
    fn removing_a_default_override_does_not_reactivate_a_duplicate() {
        let text = "taa = 1\ntaa = default\n";
        let cleaned = rewrite(text, &Values::new()).unwrap();
        assert!(parse(&cleaned).is_empty());
    }

    /// DLSS 5 (Neural Rendering) lives in settings.ini as `neural_rendering`, the key the game's F1 menu writes: absent
    /// (off, the game's default) until a switch writes it, `on` and `off` read back, the last line wins as in the game.
    #[test]
    fn neural_rendering_is_read_and_written_in_settings_ini() {
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(load(temp.path()).unwrap().get(NEURAL_RENDERING), None);

        let on = save(temp.path(), &Values::from([(NEURAL_RENDERING.into(), "on".into())])).unwrap();
        assert_eq!(on[NEURAL_RENDERING], "on");
        let text = fs::read_to_string(path(temp.path())).unwrap();
        assert!(text.contains("[picture]\r\nneural_rendering = on\r\n"), "{text:?}");
        assert_eq!(load(temp.path()).unwrap()[NEURAL_RENDERING], "on");

        let off = save(temp.path(), &Values::from([(NEURAL_RENDERING.into(), "off".into())])).unwrap();
        assert_eq!(off[NEURAL_RENDERING], "off");
        let text = fs::read_to_string(path(temp.path())).unwrap();
        assert_eq!(text.matches("neural_rendering").count(), 1, "{text:?}");
        assert!(text.contains("neural_rendering = off"));

        // As the game writes it (F1), in any case; the last line wins; a value it does not know is not read.
        assert_eq!(parse("[picture]\nneural_rendering = ON\n")[NEURAL_RENDERING], "on");
        assert_eq!(parse("neural_rendering = on\nneural_rendering = off\n")[NEURAL_RENDERING], "off");
        assert_eq!(parse("neural_rendering = 1\n")[NEURAL_RENDERING], "on");
        assert_eq!(parse("neural_rendering = maybe\n").get(NEURAL_RENDERING), None);
        assert!(rewrite("", &Values::from([(NEURAL_RENDERING.into(), "maybe".into())])).is_err());

        // Back to the default takes the line out.
        save(temp.path(), &Values::from([(NEURAL_RENDERING.into(), DEFAULT.into())])).unwrap();
        assert_eq!(load(temp.path()).unwrap().get(NEURAL_RENDERING), None);
    }

    /// The key is known once, whether the game's settings.rs defines it yet or not; when it does, as an off/on switch
    /// the launcher writes into settings.ini.
    #[test]
    fn neural_rendering_is_one_off_on_key() {
        let found: Vec<_> = keys().filter(|def| def.key == NEURAL_RENDERING).collect();
        assert_eq!(found.len(), 1);
        let def = found[0];
        assert!(!def.at_launch);
        assert_eq!(def.page, Page::Picture);
        let choices: Vec<_> = def.choices.iter().map(|choice| choice.text).collect();
        assert!(choices.contains(&"off") && choices.contains(&"on"), "{choices:?}");
    }

    /// The output size is one line of settings.ini that the game's F1 menu and the launcher both write: F1's choice is
    /// read back (the launcher's row then shows it), another setting written by the launcher leaves it, the launcher's
    /// own choice replaces it, and `default` stays written so it is told from a file no side wrote it in yet.
    #[test]
    fn the_output_size_is_shared_with_f1_in_settings_ini() {
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(load(temp.path()).unwrap().get("resolution"), None);

        // As the game's F1 menu writes it (`settings::file::File::set`): under [picture], at once.
        atomic_write(&path(temp.path()), b"[picture]\nframe_rate = 60\nresolution = 2560x1440\n").unwrap();
        assert_eq!(load(temp.path()).unwrap()["resolution"], "2560x1440");
        let other = save(temp.path(), &Values::from([("frame_rate".into(), "30".into())])).unwrap();
        assert_eq!(other["resolution"], "2560x1440");
        let text = fs::read_to_string(path(temp.path())).unwrap();
        assert!(text.contains("resolution = 2560x1440"), "{text:?}");

        let mine = save(temp.path(), &Values::from([("resolution".into(), "1920x1080".into())])).unwrap();
        assert_eq!(mine["resolution"], "1920x1080");
        let text = fs::read_to_string(path(temp.path())).unwrap();
        assert_eq!(text.matches("resolution").count(), 1, "{text:?}");

        let default = save(temp.path(), &Values::from([("resolution".into(), DEFAULT.into())])).unwrap();
        assert_eq!(default["resolution"], DEFAULT);
        let text = fs::read_to_string(path(temp.path())).unwrap();
        assert!(text.contains("resolution = default"), "{text:?}");
        assert_eq!(rewrite(&text, &Values::new()).unwrap(), text);

        // F1's own `default`; a size written by hand as the game also reads it.
        assert_eq!(parse("[picture]\nresolution = default\n")["resolution"], DEFAULT);
        assert_eq!(parse("resolution = 1440p\n")["resolution"], "2560x1440");
        assert_eq!(parse("resolution = 4K\n")["resolution"], "3840x2160");
        assert_eq!(parse("resolution = 1920x1080\nresolution = 1280x720\n")["resolution"], "1280x720");
        assert!(rewrite("", &Values::from([("resolution".into(), "800x600".into())])).is_err());
    }
}
