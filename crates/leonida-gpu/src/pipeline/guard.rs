//! The game keeps the pipelines `warm-bad.txt` and `warm-suspect.txt` list out: it never makes one (`super::make`,
//! `Pending::make`).
//!
//! Leonida: the reading of `warm-bad.txt` from Mandy's `pipeline/guard.rs` (avant-fork-0912), as it was. Not
//! ported: that file's guard against the driver's compiler crashing on a worker (its vectored exception handler,
//! the watcher that names the pipeline in `warm-bad.txt`, `note_bad` and `add_bad`); on this base the precompile
//! before the title (`leonida warm`) names such pipelines. The file is beside the pipelines
//! (`super::library::folder`), and the book is `super::known`, as Mandy's.

use std::collections::HashMap;
use std::sync::Mutex;

/// The pipelines the compiler crashed on, beside the pipeline library
/// (`leonida warm` reads and writes it too: one key to a line, then
/// anything; `#` begins a comment).
const BAD_FILE: &str = super::known::BAD_FILE;

/// Leonida: the pipelines that ended a precompile's process once, of the same form ([`super::known::SUSPECT_FILE`]):
/// kept out as [`BAD_FILE`]'s until the next precompile makes them (then they leave it) or names them in
/// [`BAD_FILE`]. The game never makes one in the meantime: a real crash of the driver's compiler there would end it.
const SUSPECT_FILE: &str = super::known::SUSPECT_FILE;

/// The keys of the pipelines `warm-bad.txt` beside the pipeline library
/// lists (the compiler crashed on them, or they ended a precompile's
/// process), loaded on first use, each with the reason its line gives.
static BAD_KEYS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

pub(super) fn bad_keys<R>(f: impl FnOnce(&mut HashMap<String, String>) -> R) -> R {
    let mut keys = BAD_KEYS.lock().unwrap_or_else(|e| e.into_inner());
    let keys =
        keys.get_or_insert_with(|| read_bad(super::library::folder().as_deref()));
    f(keys)
}

/// The keys `warm-bad.txt` and `warm-suspect.txt` in `dir` list, as [`bad_keys`] loads them. (Leonida: in a function
/// of its own for its test.)
fn read_bad(dir: Option<&std::path::Path>) -> HashMap<String, String> {
    let Some(dir) = dir else { return HashMap::new() };
    let fingerprint = current_fingerprint();
    // The suspects first: a key in both keeps the reason `warm-bad.txt` gives.
    let mut keys = HashMap::new();
    for name in [SUSPECT_FILE, BAD_FILE] {
        if let Ok(listed) = std::fs::read_to_string(dir.join(name)) {
            keys.extend(parse_bad_for(&listed, fingerprint.as_deref()));
        }
    }
    keys
}

/// The reason `warm-bad.txt` gives for `key` ("" for a line that gives
/// none), if it lists it: such a pipeline is not made.
pub(super) fn bad_reason(key: &str) -> Option<String> {
    bad_keys(|keys| keys.get(key).cloned())
}

/// The fingerprint `LEONIDA_WARM_BAD_FP=1` reads `warm-bad.txt` under: this run's translator and
/// driver ([`super::known::fingerprint`]); none when the switch is off or the host is not up yet
/// (then every line counts, the safe side).
fn current_fingerprint() -> Option<String> {
    (super::known::bad_fp_on() && crate::host::host().is_some()).then(super::known::fingerprint)
}

/// [`parse_bad`] for a run under `fingerprint`: a line `<key> fp=<other>` of another translator or
/// driver does not keep its pipeline out (the precompile tried it again there); lines without a
/// fingerprint do ([`super::known::bad_entry`]). `None`: every line, as [`parse_bad`].
fn parse_bad_for(listed: &str, fingerprint: Option<&str>) -> HashMap<String, String> {
    let Some(fingerprint) = fingerprint else { return parse_bad(listed) };
    listed
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| super::known::bad_entry(line, fingerprint))
        .map(|(key, why)| (key.to_owned(), why.to_owned()))
        .collect()
}

/// The keys `warm-bad.txt` lists, each with the reason its line gives
/// ([`super::known::bad_why`]): the first word of each line that is not a
/// comment, nor the line of a precompile's process that was interrupted
/// ([`super::known::interrupted`]: no pipeline's fault).
fn parse_bad(listed: &str) -> HashMap<String, String> {
    use super::known::{bad_why, interrupted};
    listed
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| Some((line.split_whitespace().next()?, bad_why(line))))
        .filter(|(_, why)| !interrupted(why))
        .map(|(key, why)| (key.to_owned(), why.to_owned()))
        .collect()
}

/// What the run says of a pipeline it does not make because `warm-bad.txt`
/// lists it, with the reason the line gives (`why`) if it gives one.
pub(super) fn not_made(why: &str) -> String {
    if why.is_empty() {
        "not made: listed in warm-bad.txt".to_owned()
    } else {
        format!("not made: listed in warm-bad.txt ({why})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Leonida: the game reads `warm-bad.txt` from its folder (as [`bad_keys`] loads it): every key it lists
    /// with its reason, comments and an interrupted process's line left out; nothing without the file.
    #[test]
    fn warm_bad_is_read_from_the_pipelines_folder() {
        let dir = std::env::temp_dir().join(format!("leonida-guard-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(read_bad(Some(&dir)).is_empty(), "no file");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(BAD_FILE),
            "# a comment\n0123456789abcdef0123456789abcdef exit code: 0xc0000005\nfedcba9876543210fedcba9876543210 exit code: 0xc000013a\n",
        )
        .unwrap();
        let bad = read_bad(Some(&dir));
        assert_eq!(bad.len(), 1, "{bad:?}");
        assert!(bad["0123456789abcdef0123456789abcdef"].contains("0xc0000005"));
        assert!(read_bad(None).is_empty());
        // Leonida: a pipeline that ended a precompile's process once (`warm-suspect.txt`) is kept out too, until the
        // next precompile makes it; an interrupt's line there keeps nothing out either. The header of a list of two
        // strikes is a comment.
        std::fs::write(dir.join(BAD_FILE), format!("{}\n", super::super::known::TWO_STRIKES)).unwrap();
        std::fs::write(
            dir.join(SUSPECT_FILE),
            "00112233445566778899aabbccddeeff hung for 180 s\nfedcba9876543210fedcba9876543210 exit code: 0xc000013a\n",
        )
        .unwrap();
        let bad = read_bad(Some(&dir));
        assert_eq!(bad.len(), 1, "{bad:?}");
        assert_eq!(bad["00112233445566778899aabbccddeeff"], "hung for 180 s");
        // In both: `warm-bad.txt`'s reason.
        std::fs::write(dir.join(BAD_FILE), "00112233445566778899aabbccddeeff exit code: 0xc0000005\n").unwrap();
        assert_eq!(read_bad(Some(&dir))["00112233445566778899aabbccddeeff"], "exit code: 0xc0000005");
        // The suspects alone, `warm-bad.txt` gone.
        std::fs::remove_file(dir.join(BAD_FILE)).unwrap();
        assert_eq!(read_bad(Some(&dir)).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Leonida (this base): the game reads `warm-bad.txt` from its own pipelines folder (`super::library::folder`) the
    /// first time it asks ([`bad_reason`]), so a listed pipeline is kept out of the run. In a process of its own: the
    /// list and the folder are read once a run.
    #[test]
    fn the_game_keeps_out_what_warm_bad_in_its_folder_lists() {
        const CHILD: &str = "GUARD_TEST_PIPELINES_DIR";
        let key = "0123456789abcdef0123456789abcdef";
        if let Some(dir) = std::env::var_os(CHILD) {
            super::super::library::use_pipeline_cache(std::path::PathBuf::from(dir));
            println!(
                "bad {}",
                bad_reason(key).unwrap_or_else(|| "none".to_owned())
            );
            return;
        }
        let dir = std::env::temp_dir().join(format!("leonida-guard-game-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(BAD_FILE), format!("{key} exit code: 0xc0000005\n")).unwrap();
        let out = std::process::Command::new(std::env::current_exe().expect("this test binary"))
            .args([
                "--exact",
                "pipeline::guard::tests::the_game_keeps_out_what_warm_bad_in_its_folder_lists",
                "--nocapture",
            ])
            .env(CHILD, &dir)
            .env_remove("LEONIDA_WARM_BAD_FP")
            .output()
            .expect("the test binary started again");
        let _ = std::fs::remove_dir_all(&dir);
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{said}");
        assert!(said.contains("bad exit code: 0xc0000005"), "{said}");
    }

    /// Under `LEONIDA_WARM_BAD_FP=1` a line of another fingerprint no longer keeps its pipeline out
    /// of the run; one of this fingerprint, or without one, does.
    #[test]
    fn warm_bad_lines_of_another_fingerprint_do_not_keep_a_pipeline_out() {
        let (a, b, c) = ("0123456789abcdef0123456789abcdef", "fedcba9876543210fedcba9876543210", "00112233445566778899aabbccddeeff");
        let (now, then) = ("00000000000000aa", "00000000000000bb");
        let listed = format!("# {a}
{a} fp={then} crashed
{b} fp={now} crashed
{c} exit code 1
");
        let kept = parse_bad_for(&listed, Some(now));
        assert!(!kept.contains_key(a) && kept.contains_key(b) && kept.contains_key(c));
        // Without a fingerprint (switch off): the first word of every line, as before.
        let all = parse_bad_for(&listed, None);
        assert!(all.contains_key(a) && all.contains_key(b) && all.contains_key(c));
        assert_eq!(all, parse_bad(&listed));
    }

    /// A line of a precompile's process that was interrupted (`exit code: 0xc000013a`, Ctrl+C or
    /// its console closed) keeps no pipeline out of the run, with the fingerprint switch or
    /// without; a crash's line does, and keeps its reason. Comments stay comments.
    #[test]
    fn an_interrupted_precompile_keeps_no_pipeline_out_of_the_run() {
        let (a, b) = ("0123456789abcdef0123456789abcdef", "fedcba9876543210fedcba9876543210");
        let (c, d) = ("00112233445566778899aabbccddeeff", "ffeeddccbbaa99887766554433221100");
        let now = "00000000000000aa";
        let listed = format!(
            "# {d} exit code: 0xc0000005\n{a} exit code: 0xc000013a\n{b} exit code: 0xc0000005\n{c} fp={now} EXIT CODE: 0XC000013A\n"
        );
        for fingerprint in [None, Some(now)] {
            let kept = parse_bad_for(&listed, fingerprint);
            assert!(!kept.contains_key(a) && !kept.contains_key(c), "{fingerprint:?}: {kept:?}");
            assert!(!kept.contains_key(d) && !kept.contains_key("#"), "{fingerprint:?}: {kept:?}");
            assert_eq!(kept.get(b).map(String::as_str), Some("exit code: 0xc0000005"), "{fingerprint:?}");
        }
    }

    /// The run says a pipeline it does not make is listed in `warm-bad.txt`, with the reason the
    /// line gives if it gives one; not that the driver's compiler crashed on it, which the line
    /// may not say.
    #[test]
    fn a_listed_pipeline_is_not_made_with_the_reason_its_line_gives() {
        let listed = parse_bad("k1 exit code: 0xc0000005\nk2 fp=00000000000000aa hung for 180 s\nk3\n");
        assert_eq!(not_made(&listed["k1"]), "not made: listed in warm-bad.txt (exit code: 0xc0000005)");
        assert_eq!(not_made(&listed["k2"]), "not made: listed in warm-bad.txt (hung for 180 s)");
        assert_eq!(not_made(&listed["k3"]), "not made: listed in warm-bad.txt");
    }
}
