//! What the player set for the usual engine (`settings.ini`: its launcher and its own menu write it), taken over into this engine's file before a start.
//!
//! Each of the two has its file, for their options are not the same, and neither writes into the other's. A value is taken when it is another one than
//! at the last start with this engine: so the last change counts, wherever it was made, and one made in this engine's menu is not undone by the next
//! start. What was there at that start stands in a file beside them.
use std::collections::BTreeMap;
use std::path::Path;

use leonida_native_game::settings::{Setting, taken_as};

use super::{file, one_writes, read, write};

/// Beside the settings: what the usual engine's file had at the last start with this one.
const SEEN: &str = "native-settings.seen";

/// What came of it, for the log: `key = value` each.
#[derive(Debug, Default, PartialEq)]
pub struct Carried {
    pub taken: Vec<String>,
    /// What the player set there that this engine has nothing for, or not that value of.
    pub lacking: Vec<String>,
}

fn is_default(value: &str) -> bool {
    value.eq_ignore_ascii_case("default")
}

/// Takes over what changed in `theirs` since the last time into `ours`.
pub fn carry(theirs: &Path, ours: &Path) -> std::io::Result<Carried> {
    let _one = one_writes();
    let said = read(theirs)?.unwrap_or_default();
    let said = file::File::parse(&said);
    // (Of a key that stands there twice the last value counts.)
    let now: BTreeMap<&str, &str> = said.entries().map(|e| (e.key, e.value)).collect();
    let seen_at = ours.with_file_name(SEEN);
    let before = read(&seen_at)?.unwrap_or_default();
    let before = file::File::parse(&before);
    let before: BTreeMap<&str, &str> = before.entries().map(|e| (e.key, e.value)).collect();

    let was = read(ours)?;
    let mut own = file::File::parse(&was.clone().unwrap_or_else(file::default_text));
    let mut came = Carried::default();
    for (&key, &value) in &now {
        let to: Option<(&Setting, &str)> = taken_as(key, value);
        if to.is_none() && !is_default(value) {
            came.lacking.push(format!("{key} = {value}"));
        }
        if before.get(key) == Some(&value) {
            continue;
        }
        match to {
            Some((of, value)) => {
                own.set(of.key, value, file::section(of.page));
                if !is_default(value) || before.contains_key(key) {
                    came.taken.push(format!("{} = {value}", of.key));
                }
            }
            // An option this engine has, with a value only the other one knows: neither that nor what was there before.
            None => {
                if let Some((of, _)) = taken_as(key, "default") {
                    own.set(of.key, "default", file::section(of.page));
                }
            }
        }
    }
    // What was taken back there is so here.
    for key in before.iter().filter(|(key, value)| !now.contains_key(*key) && !is_default(value)).map(|(key, _)| key) {
        if let Some((of, _)) = taken_as(key, "default") {
            own.set(of.key, "default", file::section(of.page));
            came.taken.push(format!("{} = default", of.key));
        }
    }
    let text = own.text();
    if was.as_deref() != Some(&text) {
        write(ours, was.as_deref(), &text)?;
    }
    let seen: String = now.iter().map(|(key, value)| format!("{key} = {value}\n")).collect();
    std::fs::write(seen_at, seen)?;
    Ok(came)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_change_counts_wherever_it_was_made() {
        let at = std::env::temp_dir().join(format!("leonida-native-carried-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(&at).unwrap();
        let (theirs, ours) = (at.join("settings.ini"), at.join("native-settings.ini"));
        let of = |key: &str| {
            let text = std::fs::read_to_string(&ours).unwrap();
            let value = file::File::parse(&text).entries().filter(|e| e.key == key).map(|e| e.value.to_owned()).last();
            value.unwrap_or_else(|| "none".into())
        };
        // Nobody set anything yet.
        assert_eq!(carry(&theirs, &ours).unwrap(), Carried::default());
        assert_eq!(of("resolution"), "default");
        std::fs::write(&theirs, "resolution = 2560x1440\nupscaler = dlss\ndlss_rr = on\nframe_generator = xefg\ntrainer = on\nhdr = default\n").unwrap();
        let came = carry(&theirs, &ours).unwrap();
        assert_eq!(came.lacking, ["trainer = on"]);
        assert_eq!(came.taken, ["ray_reconstruction = on", "frame_generator = xefg", "resolution = 2560x1440", "upscaler = dlss"]);
        assert_eq!(["resolution", "upscaler", "ray_reconstruction"].map(of), ["2560x1440", "dlss", "on"]);
        // This engine's menu changes one, and the launcher another: both stay.
        let text = std::fs::read_to_string(&ours).unwrap();
        std::fs::write(&ours, text.replace("upscaler = dlss", "upscaler = fsr")).unwrap();
        std::fs::write(&theirs, "resolution = 1920x1080\nupscaler = dlss\ndlss_rr = on\n").unwrap();
        let came = carry(&theirs, &ours).unwrap();
        assert_eq!(came.taken, ["resolution = 1920x1080", "frame_generator = default"]);
        assert_eq!(["resolution", "upscaler", "frame_generator"].map(of), ["1920x1080", "fsr", "default"]);
        // One the other engine alone can do: the default, and it is said, at every start.
        std::fs::write(&theirs, "frame_generator = dream\nupscaler = dittosr\nresolution = 1920x1080\n").unwrap();
        assert_eq!(carry(&theirs, &ours).unwrap().lacking, ["frame_generator = dream"]);
        assert_eq!((of("frame_generator"), of("upscaler")), ("default".into(), "dittosr".into()));
        assert_eq!(carry(&theirs, &ours).unwrap(), Carried { taken: Vec::new(), lacking: vec!["frame_generator = dream".into()] });
        std::fs::remove_dir_all(&at).unwrap();
    }
}
