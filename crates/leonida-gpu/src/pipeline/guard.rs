//! The game keeps the pipelines `warm-bad.txt` lists out: it never makes one (`super::make`, `Pending::make`), but those
//! that run their programs' translations in place of replacements the precompile gave up (`super::fallback`).
//!
//! Leonida: the reading of `warm-bad.txt` from Mandy's `pipeline/guard.rs` (avant-fork-0912), as it was. Not
//! ported: that file's guard against the driver's compiler crashing on a worker (its vectored exception handler,
//! the watcher that names the pipeline in `warm-bad.txt`, `note_bad` and `add_bad`); on this base the precompile
//! before the title (`leonida warm`) names such pipelines. The file is beside the pipelines
//! (`super::library::folder`), and the book is `super::known`, as Mandy's.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::Shader;
use super::fallback::{self, Ends, Standing};

/// The pipelines the compiler crashed on, beside the pipeline library
/// (`leonida warm` reads and writes it too: one key to a line, then
/// anything; `#` begins a comment).
const BAD_FILE: &str = "warm-bad.txt";

/// The keys of the pipelines `warm-bad.txt` beside the pipeline library
/// lists (the compiler crashed on them, or they ended a precompile's
/// process), loaded on first use, each with the reason its line gives.
static BAD_KEYS: Mutex<Option<Bad>> = Mutex::new(None);

/// [`BAD_KEYS`]: the keys with their reasons, and what their lines say together (`super::fallback`).
type Bad = (HashMap<String, String>, HashMap<String, Ends>);

/// Calls `f` with them, read on first use.
fn bad<R>(f: impl FnOnce(&mut Bad) -> R) -> R {
    let mut bad = BAD_KEYS.lock().unwrap_or_else(|e| e.into_inner());
    f(bad.get_or_insert_with(|| {
        let dir = super::library::folder();
        (read_bad(dir.as_deref()), read_ends(dir.as_deref()))
    }))
}

pub(super) fn bad_keys<R>(f: impl FnOnce(&mut HashMap<String, String>) -> R) -> R {
    bad(|bad| f(&mut bad.0))
}

/// What the lines of `warm-bad.txt` in `dir` say of each pipeline, under this run's fingerprint as [`read_bad`].
fn read_ends(dir: Option<&std::path::Path>) -> HashMap<String, Ends> {
    let Some(text) = dir.and_then(|dir| std::fs::read_to_string(dir.join(BAD_FILE)).ok()) else { return HashMap::new() };
    let ends = fallback::read(&text, current_fingerprint().as_deref());
    ends.into_iter().map(|(key, ends)| (key.to_owned(), ends)).collect()
}

/// How the pipeline `key` of `shaders` stands and why, if `warm-bad.txt` lists it: the same in the game and in the
/// precompile's processes ([`Ends::standing`]).
pub(super) fn standing(key: &str, shaders: &[Arc<Shader>]) -> Option<(Standing, String)> {
    let (why, ends) = bad(|(keys, ends)| Some((keys.get(key)?.clone(), ends.get(key).cloned().unwrap_or_default())))?;
    let replaced = shaders.iter().any(|s| crate::shader_replace::in_folder(&s.hash, s.stage));
    let standing = ends.standing(replaced, fallback::on());
    Some((standing, if matches!(standing, Standing::Translated { proven: true }) { ends.why } else { why }))
}

/// The keys `warm-bad.txt` in `dir` lists, as [`bad_keys`] loads them. (Leonida: in a function of its own for its
/// test.)
fn read_bad(dir: Option<&std::path::Path>) -> HashMap<String, String> {
    dir.and_then(|dir| std::fs::read_to_string(dir.join(BAD_FILE)).ok())
        .map_or_else(HashMap::new, |listed| {
            parse_bad_for(&listed, current_fingerprint().as_deref())
        })
}

/// The pipeline `key`, on which the driver's compiler faulted in the game
/// (`super::compiler_guard`): not made again in this run, and listed as one
/// that ended a precompile's process once, so the next precompile tries it in
/// a process of its own and keeps it out for good only if it ends that too.
pub(super) fn note_faulted(key: &str) {
    bad_keys(|keys| keys.insert(key.to_owned(), FAULTED_WHY.to_owned()));
    let Some(dir) = super::library::folder() else { return };
    let fingerprint = current_fingerprint();
    if let Err(e) = append_bad(&dir, key, fingerprint.as_deref()) {
        tracing::warn!(error = %e, pipeline = key, "warm-bad.txt: the faulted pipeline was not listed");
    }
}

/// What [`note_faulted`]'s line says after the key.
const FAULTED_WHY: &str = "exit code: 0xc0000005 (caught in the game)";

/// One line at the end of `warm-bad.txt` in `dir`, in a single write.
fn append_bad(dir: &std::path::Path, key: &str, fingerprint: Option<&str>) -> std::io::Result<()> {
    use std::io::Write;
    let line = match fingerprint {
        Some(fingerprint) => format!("{key} fp={fingerprint} {FAULTED_WHY}\n"),
        None => format!("{key} {FAULTED_WHY}\n"),
    };
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(BAD_FILE))?;
    file.write_all(line.as_bytes())
}

/// The fingerprint `LEONIDA_WARM_BAD_FP` (on unless `0`) reads `warm-bad.txt` under: this run's translator and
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
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(bad.len(), 1, "{bad:?}");
        assert!(bad["0123456789abcdef0123456789abcdef"].contains("0xc0000005"));
        assert!(read_bad(None).is_empty());
    }

    /// Leonida (this base): the game reads `warm-bad.txt` from its own pipelines folder (`super::library::folder`) the
    /// first time it asks ([`standing`]), so a listed pipeline is kept out of the run. In a process of its own: the
    /// list and the folder are read once a run.
    #[test]
    fn the_game_keeps_out_what_warm_bad_in_its_folder_lists() {
        const CHILD: &str = "GUARD_TEST_PIPELINES_DIR";
        let key = "0123456789abcdef0123456789abcdef";
        if let Some(dir) = std::env::var_os(CHILD) {
            super::super::library::use_pipeline_cache(std::path::PathBuf::from(dir));
            println!(
                "bad {}",
                standing(key, &[]).map_or_else(|| "none".to_owned(), |(_, why)| why)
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

    /// A pipeline that faulted in the game is listed as [`read_bad`] reads it,
    /// and not as one out for good ([`super::super::known`]'s mark).
    #[test]
    fn a_pipeline_that_faulted_in_the_game_is_listed_once_not_for_good() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = ("0123456789abcdef0123456789abcdef", "fedcba9876543210fedcba9876543210");
        std::fs::write(dir.path().join(BAD_FILE), format!("{a} exit code: 0xc0000005\n")).unwrap();
        append_bad(dir.path(), b, None).unwrap();
        let text = std::fs::read_to_string(dir.path().join(BAD_FILE)).unwrap();
        let listed = parse_bad_for(&text, None);
        assert_eq!(listed.len(), 2, "{text}");
        assert_eq!(listed[b], FAULTED_WHY);
        assert!(!super::super::known::twice(FAULTED_WHY));
        append_bad(dir.path(), b, Some("00000000000000aa")).unwrap();
        let text = std::fs::read_to_string(dir.path().join(BAD_FILE)).unwrap();
        assert!(parse_bad_for(&text, Some("00000000000000aa")).contains_key(b));
    }

    /// Under `LEONIDA_WARM_BAD_FP` a line of another fingerprint no longer keeps its pipeline out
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
