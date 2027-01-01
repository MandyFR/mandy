//! The files beside the pack with other forms of some of its programs ([`super::packed`], [`super::woven`]).
//!
//! `leonida-native` makes the pack and them, one after the other, and writes beside each what it was made for: the pack's words (the game, the kind of
//! card, the version of its programs) and its length; beside such a file the same words, the version of its forms and its own length. When a new
//! version has made its pack and then does not come to an end with such a file, the one of the version before is still there. Its forms are not those of
//! the pack's programs any more, and what was mended since is not mended in them: only a file that was made for the pack as it is is opened.
use std::path::{Path, PathBuf};

#[cfg(test)]
thread_local! {
    /// What `wanted` of both says on this thread (tests).
    pub(super) static TEST_WANTED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// The words of the note beside `of`.
fn note(of: &Path) -> Option<String> {
    let mut name = of.as_os_str().to_owned();
    name.push(".from");
    Some(std::fs::read_to_string(name).ok()?.trim().to_owned())
}

/// The file `name` beside `pack`, if there is one: or why it is not of this pack. `made_for`: what it has to be made for, out of the pack's words. A pack
/// without a note is one that somebody put there: what lies beside it is taken as it is.
pub fn file(pack: &Path, name: &str, made_for: impl Fn(&str) -> String) -> Option<Result<PathBuf, String>> {
    let file = pack.with_file_name(name);
    let bytes = std::fs::metadata(&file).ok().filter(|file| file.is_file())?.len();
    let Some(pack) = note(pack) else { return Some(Ok(file)) };
    let wanted = format!("{} {bytes}", made_for(pack.rsplit_once(' ').map_or("", |(words, _)| words)));
    let is = note(&file).unwrap_or_default();
    Some(if is == wanted { Ok(file) } else { Err(format!("{name} is not for the pack that is there: made for \"{is}\", wanted \"{wanted}\"")) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Says the words of both files for the test below: they go by variables, and those are a whole process's.
    #[test]
    fn the_words_for_the_test_below() {
        for (name, made_for) in [("packed", super::super::packed::made_for as fn(&str) -> String), ("woven", super::super::woven::made_for)] {
            println!("words of {name}: {}", made_for("game nvidia-32 7.1"));
        }
    }

    /// As the files say that players have. With other words here every NVIDIA player makes them anew, the packed one with its 490 MB, and nothing else would
    /// say so: the game and what prepares it ask the same functions.
    #[test]
    fn the_words_of_both_files_are_as_they_were() {
        let [lanes, tried] = ["LEONIDA_NATIVE_SHADER_LANES", "LEONIDA_NATIVE_PACK_LANES"];
        let said = |set: &[(&str, &str)]| {
            let mut run = std::process::Command::new(std::env::current_exe().unwrap());
            run.args(["--exact", "render::beside::tests::the_words_for_the_test_below", "--nocapture"]).env_remove(lanes).env_remove(tried);
            let said = run.envs(set.iter().copied()).output().unwrap().stdout;
            String::from_utf8_lossy(&said).lines().filter_map(|line| Some(line.split_once("words of ")?.1.trim_end().to_owned())).collect::<Vec<_>>()
        };
        // (Under Wine there are none of several lanes.)
        let with = |lanes: &str| if crate::panels::on_wine() { String::new() } else { lanes.to_owned() };
        assert_eq!(said(&[]), [format!("packed: game nvidia-32 7.1 1{}", with("-lanes")), "woven: game nvidia-32 7.1 2".to_owned()]);
        assert_eq!(said(&[(lanes, "0")]), ["packed: game nvidia-32 7.1 1", "woven: game nvidia-32 7.1 2"]);
        // (Files made to measure with are others, for both sides.)
        let others = [format!("packed: game nvidia-32 7.1 1{}", with("-lanes-adc5c689b0552cc2:4,1:2")), "woven: game nvidia-32 7.1 2-adc5c689b0552cc2:4,1:2".to_owned()];
        assert_eq!(said(&[(tried, "adc5c689b0552cc2:4, 1:2")]), others);
    }

    #[test]
    fn a_file_of_another_pack_is_left_out() {
        let at = std::env::temp_dir().join(format!("leonida-native-beside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(&at).unwrap();
        let (pack, name) = (at.join("render.pack"), "render.packed.pack");
        let opened = || file(&pack, name, |pack| format!("{pack} 1-lanes"));
        assert!(opened().is_none(), "there is none");
        std::fs::write(at.join(name), b"1234").unwrap();
        assert!(opened().is_some_and(|file| file.is_ok()), "somebody's own pack has no note");
        std::fs::write(at.join("render.pack.from"), "game nvidia-32 7.1 5\n").unwrap();
        let cases = [
            (None, false),
            (Some("game nvidia-32 7.1 1-lanes 4"), true),
            (Some("game nvidia-32 7.1 1-lanes 4\r\n"), true),
            (Some("game nvidia-32 6.1 1-lanes 4"), false),
            (Some("game nvidia-32 7 1-lanes 4"), false),
            (Some("game nvidia-32-without-rays 7.1 1-lanes 4"), false),
            (Some("another nvidia-32 7.1 1-lanes 4"), false),
            (Some("game nvidia-32 7.1 1 4"), false),
            (Some("game nvidia-32 7.1 2-lanes 4"), false),
            (Some("game nvidia-32 7.1 1-lanes 3"), false),
        ];
        for (is, wanted) in cases {
            is.map(|is| std::fs::write(at.join("render.packed.pack.from"), is).unwrap());
            assert_eq!(opened().unwrap().is_ok(), wanted, "{is:?}");
        }
        let why = opened().unwrap().unwrap_err();
        assert!(why.contains("\"game nvidia-32 7.1 1-lanes 3\"") && why.contains("\"game nvidia-32 7.1 1-lanes 4\""), "{why}");
        let _ = std::fs::remove_dir_all(&at);
    }
}
