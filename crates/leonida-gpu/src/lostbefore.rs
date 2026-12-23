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
//! of the runs before stay beside them: after as many runs without a loss nothing is kept any more. A PC that never
//! lost its card is not concerned. `LEONIDA_D3D12_DRED` set to anything says what is kept, whatever happened before.

use std::path::Path;
use std::sync::OnceLock;

/// Asked before the device is made, once.
pub(crate) fn lately() -> bool {
    static LATELY: OnceLock<bool> = OnceLock::new();
    *LATELY.get_or_init(|| {
        std::env::var_os("LEONIDA_D3D12_DRED").is_none()
            && leonida_core::Config::load().is_ok_and(|config| failed_in(&config.data_dir))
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
}
