//! The contract with the launcher: the exact lines `leonida.exe` writes that
//! `launcher/src-tauri/src/process.rs` reads (`precompile_progress`,
//! `precompile_start`, `precompile_end`, `first_start_note`, `list_not_made`,
//! `unmade`).
//!
//! These assertions read this crate's own sources (`include_str!`), not a
//! copy of the text: a word changed in `warm.rs` or `first_start.rs` fails
//! here, and the same set of lines is fed to the launcher's parsers in
//! `launcher/src-tauri/src/process.rs` (`mod launcher_contract`). Who changes
//! one line changes both sides.
//!
//! The launcher's side of the contract: `precompile_progress` reads
//! `@progress <pipelines|shaders> <made> <all> <seconds left>` (the seconds of
//! the whole preparation once this PC has been through one, so a full bar can
//! have some; 0: not known);
//! `precompile_start` reads `<n> pipelines known, … bad; <n> to make, <n>
//! processes`; `precompile_end` reads `<n> made in <s> s (` and `The pipeline
//! list is made`; `first_start_note` reads six prefixes, fixed below with the
//! `say!` that writes each; `list_not_made` reads the first start's notes when
//! its precompile failed (`The pipeline list's precompile failed (`) or was
//! stopped (`The pipeline list's precompile was stopped`), fixed below whole;
//! `unmade` reads those two, the gave-up note, and the notes when no
//! precompile ran because it could not be set up (`The pipeline list's
//! precompile could not be set up (`) or started (`The pipeline list's
//! precompile could not be started (`), also fixed below whole.

const WARM: &str = include_str!("warm.rs");
const FIRST_START: &str = include_str!("first_start.rs");

/// Whether `source` writes `text` with `say!`: the literal, in its quotes,
/// right after `say!(`, on the same line or (rustfmt breaks a long one) on the
/// next.
fn says(source: &str, text: &str) -> bool {
    let literal = format!("\"{text}\"");
    source
        .match_indices(&literal)
        .any(|(at, _)| source[..at].trim_end().ends_with("say!("))
}

/// The `@progress` line's shape, from [`crate::warm::progress_line`].
#[test]
fn the_progress_line_is_the_one_the_launcher_reads() {
    assert_eq!(
        crate::warm::progress_line("pipelines", 120, 93505, 0.0, 340.0),
        "@progress pipelines 120 93505 340"
    );
    assert_eq!(
        crate::warm::progress_line("shaders", 2048, 65536, 12.0, 0.0),
        "@progress shaders 2048 65536 0"
    );
    assert!(WARM.contains("@progress {what} {made} {all} {:.0}"));
}

/// The line that starts a precompile: what `precompile_start` parses.
#[test]
fn the_known_line_is_the_one_the_launcher_reads() {
    assert!(
        WARM.contains("\"{} pipelines known, {} made before ({mark}), {} bad; {} to make, {jobs} processes\""),
        "warm.rs no longer writes the line precompile_start parses"
    );
}

/// The summary that ends a precompile: what `precompile_end` parses.
#[test]
fn the_made_line_is_the_one_the_launcher_reads() {
    assert!(
        WARM.contains("\"{} made in {:.0} s ("),
        "warm.rs no longer writes the line precompile_end parses"
    );
}

/// The pipeline blobs' line. No launcher parser reads it today; the launcher's
/// side asserts that it is *not* an end, so adding a reader shows up there.
#[test]
fn the_blobs_line_is_the_one_the_launcher_reads() {
    assert!(
        WARM.contains("\"{} of {} kept as pipeline blobs, in {:.0} s\""),
        "warm.rs no longer writes the pipeline blobs line"
    );
}

/// The first start's note when the list is made: `precompile_end` reads it.
#[test]
fn the_list_made_note_is_the_one_the_launcher_reads() {
    assert!(
        FIRST_START.contains("\"The pipeline list is made: later starts make only what is missing.\""),
        "first_start.rs no longer writes the list-made note"
    );
}

/// A start with nothing to make. `first_start_note` reads it (its prefix
/// `pipelines: the list was made before`), not `precompile_start`, which looks
/// for ` pipelines known, `. The `({} ms)` form is the one the launcher's
/// prefix sees, so it is pinned here and not through the tests' own text.
#[test]
fn the_nothing_to_make_line_is_the_one_the_launcher_reads() {
    assert!(
        FIRST_START.contains("const NOTHING_DUE: &str = \"pipelines: the list was made before, nothing to make\";"),
        "first_start.rs no longer declares the nothing-to-make note"
    );
    assert!(
        FIRST_START.contains("\"{NOTHING_DUE} ({} ms)\""),
        "first_start.rs no longer writes the nothing-to-make note with (ms)"
    );
}

/// The note a run writes when it met pipelines the list did not have:
/// `first_start_note` reads it, through its prefix.
#[test]
fn the_met_pipelines_note_is_the_one_the_launcher_reads() {
    assert!(
        FIRST_START.contains("const MET_DUE: &str = \"pipelines: the game met pipelines while playing that are not made yet\";"),
        "first_start.rs no longer declares the met-pipelines note"
    );
    assert!(
        FIRST_START.contains("\"{MET_DUE}: {n}\""),
        "first_start.rs no longer writes the met-pipelines note with its count"
    );
}

/// The other three prefixes `first_start_note` matches, each with the `say!`
/// that writes it.
#[test]
fn the_other_first_start_notes_are_the_ones_the_launcher_reads() {
    assert!(
        FIRST_START.contains("say!(\"First start with this pipeline list: every pipeline is made now"),
        "first_start.rs no longer writes the first-start note"
    );
    assert!(
        FIRST_START.contains("say!(\"The pipeline list's precompile failed twice on this PC"),
        "first_start.rs no longer writes the gave-up note"
    );
    assert!(
        FIRST_START.contains("say!(\"Another first start is making this folder's pipelines"),
        "first_start.rs no longer writes the waiting-for-another-start note"
    );
}

/// The note when a first start's precompile failed: `list_not_made` reads it
/// (`launcher/src-tauri/src/process.rs`: the first start's end, with the list
/// not made), whole, with the error's text in its parentheses. (`unmade_why` finds their end by what is behind them: `); the next start`.)
#[test]
fn the_failed_note_is_the_one_the_launcher_reads() {
    assert!(
        FIRST_START.contains("format!(\"The pipeline list's precompile failed ({why}); the next start {next}.\")"),
        "first_start.rs no longer writes the failed note list_not_made reads"
    );
    // (And the one of a PC that never had the memory, which the launcher reads as one that could not be set up.)
    assert!(FIRST_START.contains("\"The pipeline list's precompile could not be set up (the PC had no memory for it at the last {DRY} starts, so close other programs before the next one); the game starts without it.\""));
    // (By these the launcher knows that the next start does not try it again: until the driver or the list changes, `Unmade::LastTry`, or only for now, `Unmade::Rests`.)
    for next in [
        "\"begins the game without it, for that was the second time\"",
        "\"does not try it again for now, for that was the second time: ",
        "\"begins the game without it for now, until ",
    ] {
        assert!(FIRST_START.contains(next), "first_start.rs no longer says {next}");
    }
}

/// The note when a first start's precompile was stopped: `list_not_made`
/// reads it (`launcher/src-tauri/src/process.rs`: the first start's end, with
/// the list not made).
#[test]
fn the_stopped_note_is_the_one_the_launcher_reads() {
    assert!(
        FIRST_START.contains("say!(\"The pipeline list's precompile was stopped: the next start goes on.\")"),
        "first_start.rs no longer writes the stopped note list_not_made reads"
    );
    // (And where the game goes without it then, once; and that start itself, read as one that could not be set up.)
    assert!(FIRST_START.contains("say!(\"The pipeline list's precompile was stopped: the next start of the game goes without it, "));
    assert!(FIRST_START.contains("could not be set up (the last {CUT} starts were stopped before it was through, so this one goes without it, and the next one goes on); the game starts without it.\""));
}

/// The note when a first start could not be set up (first_start.rs `ensure`:
/// the identity the list is made for could not be read): `unmade` reads it
/// (`launcher/src-tauri/src/process.rs`: no precompile ran, and a Compile
/// only ends saying it could not start), whole, with the error's text in its
/// parentheses.
#[test]
fn the_could_not_be_set_up_note_is_the_one_the_launcher_reads() {
    assert!(
        says(
            FIRST_START,
            "The pipeline list's precompile could not be set up ({e:#}); the game starts without it."
        ),
        "first_start.rs no longer writes the could-not-be-set-up note unmade reads"
    );
}

/// The note when PLAY's first start could not start its process
/// (first_start.rs `start_and_wait`): `unmade` reads it, as the one above.
#[test]
fn the_could_not_be_started_note_is_the_one_the_launcher_reads() {
    assert!(
        says(
            FIRST_START,
            "The pipeline list's precompile could not be started ({e}); the game starts without it."
        ),
        "first_start.rs no longer writes the could-not-be-started note unmade reads"
    );
}
