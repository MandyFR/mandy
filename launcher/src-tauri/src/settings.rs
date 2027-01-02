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

/// What the native engine makes of the same file.
#[allow(dead_code)]
#[path = "../../../native/crates/leonida-native-game/src/settings.rs"]
mod native;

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
    /// The choices the native engine has too; none when the setting does nothing there.
    native: Option<Vec<&'static str>>,
    /// `default_detail` with the native engine, where it is another.
    native_default: Option<&'static str>,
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
    definitions_for(cfg!(target_os = "macos"))
}

/// (`mac`: those a Mac has, with the choices it has: `title::ON_A_MAC`, and what the native engine does.)
fn definitions_for(mac: bool) -> Vec<Definition> {
    let there = |def: &&title::Setting| !mac || title::on_a_mac(def.key) != title::OnMac::Nothing && native::usual_does(def.key, DEFAULT);
    let offered = |key: &str, choice: &str| !mac || title::on_a_mac(key).has(choice) && native::usual_does(key, choice);
    SETTINGS
        .iter()
        .filter(there)
        .map(|def| Definition {
            key: def.key,
            label: def.label,
            description: def.about,
            choices: def.choices.iter().map(|choice| choice.text).filter(|choice| offered(def.key, choice)).collect(),
            default_detail: def.target.layer_default(),
            advanced: def.page == Page::Untested,
            launch_only: def.at_launch(),
            native: native::usual_does(def.key, DEFAULT).then(|| {
                let does = |choice: &&str| offered(def.key, choice) && native::usual_does(def.key, choice);
                def.choices.iter().map(|choice| choice.text).filter(does).collect()
            }),
            // (No choice of its own: the row says Auto.)
            native_default: if native::USUAL_BY_ITSELF.contains(&def.key) { Some("auto") } else { native::usual_default_here(def.key) },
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

/// A settings file's bytes, empty where there is none.
pub fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    match fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error).with_context(|| format!("Reading {}", path.display())),
    }
}

/// A settings file's text as the game reads it ([`decode`]), empty where there is none. For a reader: a byte that is
/// not text is replaced, so [`save`] reads through [`Coding`] instead.
pub fn read_optional(path: &Path) -> Result<String> {
    Ok(decode(&read_bytes(path)?))
}

/// How a settings file is written down, for [`save`] to write it back the same way.
#[derive(Clone, Copy)]
enum Coding {
    Utf8,
    /// Not UTF-8: a Windows code page (ANSI; the file does not say which). One `char` for each byte, and back: ASCII
    /// as it is, `0x80 + n` as the private-use `U+E080 + n`, never a blank that `trim` would take off a value.
    Bytes,
    /// UTF-16, in the byte order of its mark.
    Utf16(fn(u16) -> [u8; 2]),
}

impl Coding {
    /// `bytes` as a text that [`Coding::write`] turns into the same bytes, a byte order mark as `U+FEFF`. None where
    /// there is none to trust: damaged UTF-16, or NUL characters (as in UTF-16 without a mark).
    fn read(bytes: &[u8]) -> Option<(Self, String)> {
        let utf16 = |word: fn([u8; 2]) -> u16| {
            let units: Vec<u16> = bytes.chunks_exact(2).map(|c| word([c[0], c[1]])).collect();
            bytes.chunks_exact(2).remainder().is_empty().then(|| String::from_utf16(&units).ok()).flatten()
        };
        let (coding, text) = match bytes {
            [0xFF, 0xFE, ..] => (Self::Utf16(u16::to_le_bytes), utf16(u16::from_le_bytes)?),
            [0xFE, 0xFF, ..] => (Self::Utf16(u16::to_be_bytes), utf16(u16::from_be_bytes)?),
            _ => match std::str::from_utf8(bytes) {
                Ok(text) => (Self::Utf8, text.to_owned()),
                Err(_) => {
                    let rest = without_bom(bytes);
                    let mark = if rest.len() < bytes.len() { "\u{feff}" } else { "" };
                    let high = |byte: u8| char::from_u32(0xE000 + u32::from(byte)).unwrap_or(char::REPLACEMENT_CHARACTER);
                    let chars = rest.iter().map(|&byte| if byte.is_ascii() { char::from(byte) } else { high(byte) });
                    (Self::Bytes, mark.chars().chain(chars).collect())
                }
            },
        };
        (!text.contains('\0')).then_some((coding, text))
    }

    fn write(self, text: &str) -> Vec<u8> {
        match self {
            Self::Utf8 => text.as_bytes().to_vec(),
            Self::Utf16(bytes) => text.encode_utf16().flat_map(bytes).collect(),
            Self::Bytes => {
                let (mark, text) =
                    text.strip_prefix('\u{feff}').map_or((&b""[..], text), |text| (&b"\xEF\xBB\xBF"[..], text));
                // (Each char is ASCII or `U+E000 + byte`, so its low byte; what the launcher adds is ASCII.)
                mark.iter().copied().chain(text.chars().map(|c| c as u8)).collect()
            }
        }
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
    persist_patiently(file, path).with_context(|| format!("Replacing {}", path.display()))
}

/// How often what another program holds is tried again, and how long after: about 2 s in all.
const TRIES: u32 = 20;
const PAUSE: std::time::Duration = std::time::Duration::from_millis(100);

/// Windows refused because another program has the file, or one of the folder, open.
pub fn is_held(error: &std::io::Error) -> bool {
    // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

/// Puts `file` in `path`'s place, tried again for about 2 s while another program has `path` open (an antivirus, a
/// backup or the search index reading it right after a write): Windows refuses the replacement until it is closed.
fn persist_patiently(mut file: tempfile::NamedTempFile, path: &Path) -> Result<()> {
    for tried in 1.. {
        match file.persist(path) {
            Ok(_) => break,
            Err(error) if tried < TRIES && is_held(&error.error) => {
                file = error.file;
                std::thread::sleep(PAUSE);
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Renames the folder `from`, tried again for as long: no folder is renamed while a file in it is open.
pub fn rename_patiently(from: &Path, to: &Path) -> std::io::Result<()> {
    for _ in 1..TRIES {
        match fs::rename(from, to) {
            Err(error) if is_held(&error) => std::thread::sleep(PAUSE),
            done => return done,
        }
    }
    fs::rename(from, to)
}

pub fn path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("7952987A").join("settings.ini")
}

pub fn load(data_dir: &Path) -> Result<Values> {
    let bytes = read_bytes(&path(data_dir))?;
    // The text `save` rewrites, so that both make the same of a line.
    Ok(parse(&Coding::read(&bytes).map_or_else(|| decode(&bytes), |(_, text)| text)))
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
    let bytes = read_bytes(&path)?;
    let Some((coding, before)) = Coding::read(&bytes) else {
        ensure!(
            changes.is_empty(),
            "{} is damaged or in an unknown encoding, so the launcher leaves it as it is. Save it as UTF-8 in a text editor.",
            path.display()
        );
        return Ok(parse(&decode(&bytes)));
    };
    let after = rewrite(&before, changes)?;
    if before != after || !path.exists() {
        atomic_write(&path, &coding.write(&after))?;
    }
    Ok(parse(&after))
}

/// The game's F1 menu keeps some start options in a file of its own beside settings.ini (`leonida_hle::settings`
/// `menu_path`): the display mode, the streaming and card budgets and the MFG Unlocker among them. The launcher has rows
/// for these four; at their launcher default they pass nothing, and the game then takes the F1 choice
/// (`leonida run`'s `menu_choices`). The window gets the file's values with the other values, each key after
/// [`MENU_PREFIX`] ([`with_menu`]), to show the F1 choice on those rows; a change the launcher makes of one goes there
/// too ([`save_menu`]). Three more, [`SKIP_INTRO`], `vsync` and `ray_tracing`, are in this file alone: their rows read and write it.
pub const MENU_PREFIX: &str = "menu_style.";

/// The F1 menu's keys the launcher reads, each with the values the game takes from the file.
const MENU_KEYS: &[(&str, fn(&str) -> bool)] = &[
    // (On a Mac the console has this one place: its engine goes by what PLAY says alone, and F1 keeps a choice only here.)
    #[cfg(target_os = "macos")]
    (CONSOLE, |v| matches!(v, "series-s" | "series-x")),
    ("display_mode", |v| matches!(v, "borderless" | "windowed")),
    ("stream_budget", menu_budget),
    ("card_budget", menu_budget),
    ("mfg_unlocker", |v| matches!(v, "0" | "1")),
    (SKIP_INTRO, |v| matches!(v, "0" | "1")),
    ("vsync", |v| matches!(v, "0" | "1")),
    ("ray_tracing", |v| matches!(v, "0" | "1")),
];

/// The console chosen in F1 for the next start.
#[cfg(target_os = "macos")]
pub const CONSOLE: &str = "console";

/// The game starts without its opening film: `1`, or no line. A game before 2.2.0 does not know it, and keeps the line.
pub const SKIP_INTRO: &str = "skip_intro";

/// A budget as the game reads it (`parse_budget_mb`): a whole number of MB, 1 to 1,048,576.
fn menu_budget(value: &str) -> bool {
    value.bytes().all(|b| b.is_ascii_digit()) && value.parse::<u64>().is_ok_and(|mb| (1..=1_048_576).contains(&mb))
}

/// The F1 menu's own file, beside settings.ini.
pub fn menu_path(data_dir: &Path) -> std::path::PathBuf {
    path(data_dir).with_file_name("menu_style.ini")
}

/// A settings file's text as the game reads it (`leonida_hle::settings::read_text`): UTF-16 by its byte order mark,
/// else UTF-8 with a byte that is not replaced, and without a leading byte order mark.
fn decode(bytes: &[u8]) -> String {
    let utf16 = |bytes: &[u8], little: bool| {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| if little { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        _ => String::from_utf8_lossy(without_bom(bytes)).into_owned(),
    }
}

/// The F1 menu's values of [`MENU_KEYS`] in `text`, as the game reads them (`menu_values`: `key = value` lines, the
/// last one of a key counts, an empty value is none); a value the game would not take is left out.
fn parse_menu(text: &str) -> Values {
    let mut all = Values::new();
    for line in text.lines() {
        if let Some((key, value)) = line.split_once('=') {
            let (key, value) = (key.trim(), value.trim());
            if !key.is_empty() && !value.is_empty() {
                all.insert(key.to_owned(), value.to_owned());
            }
        }
    }
    MENU_KEYS
        .iter()
        .filter_map(|&(key, takes)| all.get(key).filter(|v| takes(v)).map(|v| (key.to_owned(), v.clone())))
        .collect()
}

/// The F1 menu's values the launcher reads ([`MENU_KEYS`]); none where the file is not there or cannot be read.
pub fn load_menu(data_dir: &Path) -> Values {
    fs::read(menu_path(data_dir)).map(|bytes| parse_menu(&decode(&bytes))).unwrap_or_default()
}

/// `values` (settings.ini's) with the F1 menu's values the launcher reads, each key after [`MENU_PREFIX`].
pub fn with_menu(data_dir: &Path, mut values: Values) -> Values {
    for (key, value) in load_menu(data_dir) {
        values.insert(format!("{MENU_PREFIX}{key}"), value);
    }
    values
}

/// `changes` parted: settings.ini's, and the F1 menu's ([`MENU_PREFIX`], the prefix taken off).
pub fn split_menu(changes: &Values) -> (Values, Values) {
    let mut settings = Values::new();
    let mut menu = Values::new();
    for (key, value) in changes {
        match key.strip_prefix(MENU_PREFIX) {
            Some(key) => menu.insert(key.to_owned(), value.clone()),
            None => settings.insert(key.clone(), value.clone()),
        };
    }
    (settings, menu)
}

/// `text` (the F1 menu's file) with `changes` made: a key's lines replaced by one `key = value`, or taken out for
/// `default` (the game writes nothing for a start option at its default). Every other line stays as it is; the game
/// writes the file anew from what it read, one `key = value` a line.
fn rewrite_menu(text: &str, changes: &Values) -> Result<String> {
    for (key, value) in changes {
        let takes = MENU_KEYS
            .iter()
            .find(|(k, _)| k == key)
            .map(|&(_, takes)| takes)
            .with_context(|| format!("Unknown F1 menu option {key}"))?;
        ensure!(value == DEFAULT || takes(value), "Invalid value for the F1 menu option {key}");
    }
    let mut out: Vec<String> = text
        .lines()
        .filter(|line| line.split_once('=').is_none_or(|(key, _)| !changes.contains_key(key.trim())))
        .map(str::to_owned)
        .collect();
    out.extend(changes.iter().filter(|(_, value)| *value != DEFAULT).map(|(key, value)| format!("{key} = {value}")));
    Ok(out.iter().map(|line| format!("{line}\n")).collect())
}

/// Makes `changes` of the F1 menu's options ([`MENU_KEYS`], without the prefix) in its file, written in UTF-8 (the game
/// reads it as it reads its own).
pub fn save_menu(data_dir: &Path, changes: &Values) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let path = menu_path(data_dir);
    let before = match fs::read(&path) {
        Ok(bytes) => decode(&bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error).with_context(|| format!("Reading {}", path.display())),
    };
    let after = rewrite_menu(&before, changes)?;
    if before != after {
        atomic_write(&path, after.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The F1 menu's file is read as the game reads it (UTF-8 or UTF-16, the last line of a key, an empty value none),
    /// only the four options the launcher shows and values the game takes; a change of one replaces or takes out its
    /// line and leaves every other line.
    /// The rows that do nothing with the native engine say so: by its own table, not by a list kept here.
    #[test]
    fn what_the_native_engine_makes_of_a_setting_is_told() {
        let all = definitions_for(false);
        let native = |key: &str| all.iter().find(|def| def.key == key).unwrap().native.clone();
        assert_eq!(native("trainer").as_deref(), Some(&["off", "on"][..]));
        assert_eq!(native("ultimate_edition").as_deref(), Some(&["off", "on"][..]));
        assert_eq!(native("memory_warning"), None);
        assert_eq!(native("dlss_rr").as_deref(), Some(&["off", "on"][..]), "under another name there");
        assert!(native("resolution").is_some_and(|sizes| sizes.contains(&"5120x2160") && sizes.contains(&"3840x1080")));
        for key in ["upscaler", "frame_generator", NEURAL_RENDERING, "color_cine", "frame_pacer"] {
            let all: Vec<_> = SETTINGS.iter().find(|def| def.key == key).unwrap().choices.iter().map(|choice| choice.text).collect();
            assert_eq!(native(key), Some(all), "{key}");
        }
        for key in ["resolution", "frame_rate", "frame_generation", "upscaler_mode", "reflex", "hdr", "texture_detail"] {
            assert!(native(key).is_some_and(|choices| choices.len() > 1), "{key}");
        }
        let defaults = |key: &str| all.iter().find(|def| def.key == key).map(|def| (def.default_detail, def.native_default)).unwrap();
        assert_eq!(defaults("texture_sharpness"), (Some("full"), Some("auto")), "by DLSS' model there");
        assert_eq!(defaults("upscaler_sharpening"), (Some("off"), Some("0.2")));
        assert_eq!(defaults("upscaler_mode"), (Some("quality"), None), "the same with both");
    }

    /// What a Mac has not is not sent to the window, so it has no row there: neither what needs another maker's files, nor
    /// what the native engine, the only one there, does nothing with. The file is read and written whole all the same.
    #[test]
    fn a_mac_is_told_of_the_settings_it_has() {
        let (pc, mac) = (definitions_for(false), definitions_for(true));
        let of = |all: &[Definition], key: &str| all.iter().find(|def| def.key == key).map(|def| def.choices.clone());
        assert_eq!(pc.len(), SETTINGS.len());
        for key in ["reflex", "frame_warp", "nvapi_cvv", NEURAL_RENDERING, "neural_skin", "memory_warning"] {
            assert!(of(&pc, key).is_some() && of(&mac, key).is_none(), "{key}");
        }
        assert_eq!(of(&mac, "upscaler").unwrap(), ["off", "dlss"]);
        assert_eq!(of(&mac, "frame_generator").unwrap(), ["dlss", "fsr", "mvfg"]);
        assert_eq!(of(&mac, "dlss_rr"), of(&pc, "dlss_rr"));
        assert!(of(&mac, "resolution").unwrap().contains(&"3840x1080"), "the native engine has it since 2.2.5");
        assert!(mac.iter().all(|def| def.native.as_ref() == Some(&def.choices)), "nothing is there that does nothing");
        assert_eq!(parse("upscaler = fsr\nreflex = boost\n").len(), 2);
    }

    #[test]
    fn the_f1_menus_own_options_are_read_and_kept_in_its_file() {
        let temp = tempfile::tempdir().unwrap();
        assert!(load_menu(temp.path()).is_empty(), "no file");
        let text = "console = series-s\ndisplay_mode = windowed\nstream_budget = 3000\nstream_budget = 4000\n\
                    card_budget =\nmfg_unlocker = 1\nsee = 30\n";
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        fs::create_dir_all(menu_path(temp.path()).parent().unwrap()).unwrap();
        for bytes in [text.as_bytes().to_vec(), utf16] {
            fs::write(menu_path(temp.path()), bytes).unwrap();
            #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
            let mut read = load_menu(temp.path());
            // (A Mac's is kept there: `CONSOLE`.)
            #[cfg(target_os = "macos")]
            assert_eq!(read.remove(CONSOLE).as_deref(), Some("series-s"));
            assert_eq!(
                read,
                Values::from([
                    ("display_mode".into(), "windowed".into()),
                    ("stream_budget".into(), "4000".into()),
                    ("mfg_unlocker".into(), "1".into()),
                ])
            );
        }
        // Values the game would not take are left out.
        assert!(parse_menu("display_mode = fullscreen\nstream_budget = 4000MB\ncard_budget = 0\nmfg_unlocker = on\n").is_empty());
        // With settings.ini's, after the prefix.
        let shown = with_menu(temp.path(), Values::from([("taa".into(), "on".into())]));
        assert_eq!(shown["menu_style.display_mode"], "windowed");
        assert_eq!(shown["taa"], "on");
        // A change: the key's lines replaced or taken out, the others kept.
        save_menu(temp.path(), &Values::from([("mfg_unlocker".into(), DEFAULT.into()), ("stream_budget".into(), "5000".into())])).unwrap();
        let after = fs::read_to_string(menu_path(temp.path())).unwrap();
        assert_eq!(after, "console = series-s\ndisplay_mode = windowed\ncard_budget =\nsee = 30\nstream_budget = 5000\n");
        assert_eq!(load_menu(temp.path()).get("mfg_unlocker"), None);
        #[cfg(not(target_os = "macos"))]
        assert!(save_menu(temp.path(), &Values::from([("console".into(), "series-x".into())])).is_err(), "not one of the four");
        assert!(save_menu(temp.path(), &Values::from([("display_mode".into(), "exclusive".into())])).is_err());
        // Changes parted from settings.ini's.
        let (settings, menu) = split_menu(&Values::from([
            ("taa".into(), "on".into()),
            ("menu_style.mfg_unlocker".into(), "1".into()),
        ]));
        assert_eq!(settings, Values::from([("taa".into(), "on".into())]));
        assert_eq!(menu, Values::from([("mfg_unlocker".into(), "1".into())]));
    }

    /// So has ray tracing, which is on where no line says otherwise.
    #[test]
    fn ray_tracing_is_the_f1_menus_own_choice() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(menu_path(temp.path()).parent().unwrap()).unwrap();
        for (text, shown) in [("ray_tracing = 0\n", Some("0")), ("ray_tracing = 1\n", Some("1")), ("ray_tracing = off\n", None)] {
            fs::write(menu_path(temp.path()), text).unwrap();
            assert_eq!(with_menu(temp.path(), Values::new()).get("menu_style.ray_tracing").map(String::as_str), shown, "{text:?}");
        }
        for (choice, after) in [("0", "ray_tracing = 0\n"), (DEFAULT, "")] {
            save_menu(temp.path(), &Values::from([("ray_tracing".into(), choice.into())])).unwrap();
            assert_eq!(fs::read_to_string(menu_path(temp.path())).unwrap(), after);
        }
    }

    /// VSync has one place, the F1 menu's file: what the game's menu wrote is what the launcher shows, and the other way
    /// round. Off is no line, as the game writes it.
    #[test]
    fn vsync_is_the_f1_menus_own_choice() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(menu_path(temp.path()).parent().unwrap()).unwrap();
        for (text, shown) in [("vsync = 1\n", Some("1")), ("vsync = 0\n", Some("0")), ("vsync = on\n", None), ("", None)] {
            fs::write(menu_path(temp.path()), text).unwrap();
            let values = with_menu(temp.path(), Values::new());
            assert_eq!(values.get("menu_style.vsync").map(String::as_str), shown, "{text:?}");
        }
        fs::write(menu_path(temp.path()), "see = 30\n").unwrap();
        for (choice, after) in [("1", "see = 30\nvsync = 1\n"), (DEFAULT, "see = 30\n")] {
            save_menu(temp.path(), &Values::from([("vsync".into(), choice.into())])).unwrap();
            assert_eq!(fs::read_to_string(menu_path(temp.path())).unwrap(), after);
        }
        assert!(save_menu(temp.path(), &Values::from([("vsync".into(), "2".into())])).is_err());
    }

    #[test]
    fn a_file_that_is_not_utf8_is_read_and_written_back_as_it_was() {
        let temp = tempfile::tempdir().unwrap();
        let ini = path(temp.path());
        fs::create_dir_all(ini.parent().unwrap()).unwrap();
        let off = Values::from([("trainer".into(), "off".into())]);

        // A code page's bytes (Windows-1252 and 1251 alike), with and without a UTF-8 mark.
        let ansi: &[u8] = b"; r\xE9glage \x80 \xEF\xF0\xE8\x85\r\n[picture]\r\ntrainer = on ; gr\xE2ce\xA0\r\nmine = Andr\xE9\xA0\r\n";
        let after: &[u8] = b"; r\xE9glage \x80 \xEF\xF0\xE8\x85\r\n[picture]\r\ntrainer = off ; gr\xE2ce\xA0\r\nmine = Andr\xE9\xA0\r\n";
        // UTF-16, both byte orders.
        let text = "\u{feff}; r\u{e9}glage \u{20ac} \u{43f} \u{1f3ae}\r\n[picture]\r\ntrainer = on\r\n";
        let wide = |text: &str, bytes: fn(u16) -> [u8; 2]| text.encode_utf16().flat_map(bytes).collect::<Vec<u8>>();
        let changed = text.replace("trainer = on", "trainer = off");
        for (before, after) in [
            (ansi.to_vec(), after.to_vec()),
            ([b"\xEF\xBB\xBF".as_slice(), ansi].concat(), [b"\xEF\xBB\xBF".as_slice(), after].concat()),
            (wide(text, u16::to_le_bytes), wide(&changed, u16::to_le_bytes)),
            (wide(text, u16::to_be_bytes), wide(&changed, u16::to_be_bytes)),
        ] {
            fs::write(&ini, &before).unwrap();
            assert_eq!(load(temp.path()).unwrap()["trainer"], "on");
            assert_eq!(save(temp.path(), &off).unwrap()["trainer"], "off");
            assert_eq!(fs::read(&ini).unwrap(), after);
        }

        // Half a UTF-16 character, a lone surrogate, NUL bytes: left alone, and said.
        for damaged in [&b"\xFF\xFEt"[..], b"\xFF\xFE\x00\xD8", b"t\0a\0a\0"] {
            fs::write(&ini, damaged).unwrap();
            load(temp.path()).unwrap();
            save(temp.path(), &Values::new()).unwrap();
            assert!(save(temp.path(), &off).is_err());
            assert_eq!(fs::read(&ini).unwrap(), damaged);
        }
    }

    #[test]
    fn a_code_page_byte_beside_a_value_is_not_a_blank() {
        let temp = tempfile::tempdir().unwrap();
        let ini = path(temp.path());
        fs::create_dir_all(ini.parent().unwrap()).unwrap();
        // 0x85 and 0xA0, which are blanks as `U+0085` and `U+00A0`: neither line says `default`.
        for odd in [&b"default\x85"[..], b"default\xA0", b"\x85default", b"\xA0default"] {
            let file = |trainer: &[u8]| {
                [b"[picture]\r\nneural_rendering = on\r\nneural_rendering = ".as_slice(), odd, b"\r\ntrainer = ", trainer, b"\r\n"]
                    .concat()
            };
            fs::write(&ini, file(b"on")).unwrap();
            assert_eq!(load(temp.path()).unwrap()[NEURAL_RENDERING], "on");
            assert_eq!(save(temp.path(), &Values::new()).unwrap()[NEURAL_RENDERING], "on");
            assert_eq!(fs::read(&ini).unwrap(), file(b"on"));
            save(temp.path(), &Values::from([("trainer".into(), "off".into())])).unwrap();
            assert_eq!(fs::read(&ini).unwrap(), file(b"off"));
        }
    }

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
            "tree_quality = ultra ; mine\r\n",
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
        // The game holds the trees at Medium: what the player wrote stays theirs.
        assert!(updated.contains("tree_quality = ultra ; mine"), "{updated:?}");
        assert_eq!(loaded["water_quality"], "high");
        assert_eq!(loaded["frame_rate"], "30");
        assert_eq!(loaded, load(temp.path()).unwrap());
        // The output size the game's F1 menu wrote stays, with its comment, and is read.
        assert!(updated.contains("resolution = 1280x720 ; launch only"), "{updated:?}");
        assert_eq!(loaded["resolution"], "1280x720");
        assert!(!updated.contains(" = default"));
        assert_eq!(rewrite(&updated, &edits).unwrap(), updated);
    }

    /// A file another program has open for a moment (an antivirus, the search index) is replaced once it is closed.
    #[cfg(windows)]
    #[test]
    fn a_file_held_for_a_moment_is_still_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("launcher-config.json");
        fs::write(&path, b"before").unwrap();
        // No sharing at all: neither read, write nor delete.
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let holder = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(350));
            drop(held);
        });
        atomic_write(&path, b"after").unwrap();
        holder.join().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"after");
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1, "no temporary file left");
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
