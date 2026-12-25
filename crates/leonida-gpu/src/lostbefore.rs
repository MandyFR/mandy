//! Whether the card was lost in one of the last runs on this PC.
//!
//! A card that is lost says little: that it did not answer, or that the driver was reset. Which command it stood at is
//! known with `LEONIDA_D3D12_DRED=1` alone, which costs a good part of the frame rate, so nobody plays with it, and a
//! player who loses the card again and again sends the same line each time. The other half of that data, the address a
//! shader read or wrote where nothing was and what lay there before, asks only that the runtime keep a note of each
//! allocation (its cost was not measured here). It is kept for the runs after a loss: the next one then says whether the card read freed memory,
//! and whose, or merely stood.
//!
//! A run whose card failed says so in its last steps (`leonida_loader::last_steps`, `leonida_core::runinfo`), and those
//! of the runs before stay beside them: after as many runs without a loss nothing is kept any more. Versions before 2.2.0
//! did not say it there; they, too, wrote each loss with its time in `crashes.log`, which counts for a week: the first
//! run of this version on such a PC knows. A PC that never lost its card is not concerned. `LEONIDA_D3D12_DRED` set to anything says what is kept, whatever happened before.

use std::path::Path;
use std::sync::OnceLock;

/// Asked before the device is made, once.
pub(crate) fn lately() -> bool {
    static LATELY: OnceLock<bool> = OnceLock::new();
    *LATELY.get_or_init(|| {
        std::env::var_os("LEONIDA_D3D12_DRED").is_none()
            && leonida_core::Config::load().is_ok_and(|config| {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_secs());
                failed_in(&config.data_dir) || wrote_loss(&config.data_dir, now)
            })
    })
}

/// How long a loss in `crashes.log` counts, in seconds.
const WEEK: u64 = 7 * 24 * 3600;
/// Of `crashes.log`, the end that is read: some hundred crashes.
const READ: usize = 128 << 10;

/// Whether a title's `crashes.log` in `data` has a loss of the card in the week before `now` (seconds, unix time).
fn wrote_loss(data: &Path, now: u64) -> bool {
    let titles = std::fs::read_dir(data).into_iter().flatten().flatten();
    titles
        .filter_map(|title| std::fs::read(title.path().join("crashes.log")).ok())
        .any(|text| lost_lately(&String::from_utf8_lossy(&text[text.len().saturating_sub(READ)..]), now))
}

/// The same of the text: `unix time <seconds>, process <id>`, then what ended the run.
fn lost_lately(crashes: &str, now: u64) -> bool {
    let mut at = None;
    crashes.lines().any(|line| {
        if let Some(rest) = line.strip_prefix("unix time ") {
            at = rest.split(',').next().and_then(|seconds| seconds.trim().parse::<u64>().ok());
            return false;
        }
        line.starts_with("leonida: host GPU failure: ")
            && line.contains("device removed")
            && at.is_some_and(|at| now.saturating_sub(at) < WEEK)
    })
}

/// Whether the last steps of a title's runs in `data` (`<data>/<title>/last-steps*.txt`) tell of a card that failed.
fn failed_in(data: &Path) -> bool {
    let titles = std::fs::read_dir(data).into_iter().flatten().flatten();
    titles
        .filter_map(|title| std::fs::read_dir(title.path()).ok())
        .flat_map(|files| files.flatten())
        .filter(|file| file.file_name().to_str().is_some_and(|name| name.starts_with("last-steps") && name.ends_with(".txt")))
        .filter_map(|file| std::fs::read(file.path()).ok())
        .any(|steps| says_failed(&steps))
}

fn says_failed(steps: &[u8]) -> bool {
    let said = leonida_core::runinfo::CARD_FAILED.as_bytes();
    steps.windows(said.len()).any(|at| at == said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_lost_in_one_of_the_last_runs_is_found() {
        let data = tempfile::tempdir().unwrap();
        assert!(!failed_in(&data.path().join("nothing there")));
        let title = data.path().join("7952987A");
        std::fs::create_dir_all(&title).unwrap();
        std::fs::write(data.path().join("last-steps.txt"), "not a title's").unwrap();
        let line = |what: &str| format!("06:10:28.114 [12032] {what:<96}\n");
        let closed = line("the end: window closed, Alt and F4 held");
        std::fs::write(title.join("last-steps.txt"), &closed).unwrap();
        std::fs::write(title.join("last-steps.1.txt"), &closed).unwrap();
        // Another file that quotes it is not one of a run.
        std::fs::write(title.join("crashes.log"), leonida_core::runinfo::CARD_FAILED).unwrap();
        assert!(!failed_in(data.path()));
        let lost = format!("{closed}{}", line(&format!("{}: host GPU device removed", leonida_core::runinfo::CARD_FAILED)));
        std::fs::write(title.join("last-steps.3.txt"), lost).unwrap();
        assert!(failed_in(data.path()));
    }

    /// What every version writes when the card is lost, and what else is in that file.
    #[test]
    fn a_loss_an_earlier_version_wrote_counts_for_a_week() {
        let then = 1_797_737_886;
        let loss = "leonida: host GPU failure: host GPU device removed after 12 submissions sent ahead of 266 lists";
        let panic = "leonida: panic on thread \"main\": panicked at stdio.rs:1166:9:";
        let text = format!("unix time {}, process 32628\n{panic}\nno more\n\nunix time {then}, process 34880\n{loss}\n\n", then - 40_000);
        assert!(lost_lately(&text, then + 60));
        assert!(lost_lately(&text, then + WEEK - 1));
        assert!(!lost_lately(&text, then + WEEK));
        // A later crash that is none, a loss whose block was cut off at the start, a failure with the card there.
        assert!(!lost_lately(&format!("unix time {then}, process 1\n{panic}\n"), then + 60));
        assert!(!lost_lately(loss, then + 60));
        assert!(!lost_lately(&format!("unix time {then}, process 1\nleonida: host GPU failure: no list\n"), then + 60));
        let data = tempfile::tempdir().unwrap();
        assert!(!wrote_loss(data.path(), then + 60));
        let title = data.path().join("7952987A");
        std::fs::create_dir_all(&title).unwrap();
        std::fs::write(title.join("crashes.log"), text).unwrap();
        assert!(wrote_loss(data.path(), then + 60));
    }
}
