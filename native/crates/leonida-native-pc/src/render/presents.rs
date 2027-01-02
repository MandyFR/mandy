//! The window's last present, for the report on a card that stands and on a game that stands still (`standing.rs`, `system/ending.rs`).
//!
//! A queue can stand at a present, or behind one for whoever makes pictures there (Streamline has the queue that presents wait until those are made). That is no list of ours and
//! no word of the game's, and the report said only that it was at neither. Behind what it says of the lists with the window's picture stands now when the last present
//! began, whether it came back, and how far Streamline is.
//!
//! Whoever presents leaves three numbers here: no lock, and no wait.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

struct Presents {
    /// When the last began ([`now`]; 0: there was none).
    began: AtomicU64,
    /// The microseconds it took, and one more (0: it is not back).
    took: AtomicU64,
    /// [`THROUGH`], [`MAKES`].
    how: AtomicU8,
}

/// The window's buffers are Streamline's; pictures are generated.
const THROUGH: u8 = 1;
const MAKES: u8 = 2;

static WINDOW: Presents = Presents::NEW;

/// Microseconds since this was first asked, never nought.
pub(super) fn now() -> u64 {
    static SINCE: OnceLock<Instant> = OnceLock::new();
    SINCE.get_or_init(Instant::now).elapsed().as_micros() as u64 + 1
}

/// A present begins. `through`: the window's buffers are Streamline's; `makes`: pictures are generated, by it or by others. (One at a time: the window's turn is taken.)
pub(super) fn begins(through: bool, makes: bool) {
    WINDOW.begins(now(), through, makes);
}

pub(super) fn is_back() {
    WINDOW.is_back(now());
}

/// For the report. (Nobody is waited for.)
pub(super) fn told() -> String {
    WINDOW.told(now()) + &super::streamline::told()
}

/// So many seconds between two such times.
pub(super) fn seconds(from: u64, to: u64) -> f64 {
    to.saturating_sub(from) as f64 / 1e6
}

impl Presents {
    const NEW: Presents = Presents { began: AtomicU64::new(0), took: AtomicU64::new(0), how: AtomicU8::new(0) };

    fn begins(&self, now: u64, through: bool, makes: bool) {
        self.took.store(0, Relaxed);
        self.how.store(u8::from(through) * THROUGH | u8::from(makes) * MAKES, Relaxed);
        self.began.store(now, Relaxed);
    }

    fn is_back(&self, now: u64) {
        self.took.store(now.saturating_sub(self.began.load(Relaxed)) + 1, Relaxed);
    }

    fn told(&self, now: u64) -> String {
        let [began, took] = [&self.began, &self.took].map(|n| n.load(Relaxed));
        if began == 0 {
            return "; the window has shown nothing yet".into();
        }
        let who = match self.how.load(Relaxed) {
            0 => "without generated pictures",
            MAKES => "with pictures generated without Streamline",
            THROUGH => "through Streamline and without generated pictures",
            _ => "through Streamline and with its generated pictures",
        };
        let back = took.checked_sub(1).map_or_else(|| "HAS NOT COME BACK".to_owned(), |took| format!("came back after {} ms", took / 1000));
        format!("; the window's last present, {who}, began {:.1} s ago and {back}", seconds(began, now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_says_whether_the_last_present_came_back() {
        let p = Presents::NEW;
        let told = |now: u64| p.told(now).strip_prefix("; the window's last present, without generated pictures, began ").map(str::to_owned);
        assert_eq!(p.told(9_000_000), "; the window has shown nothing yet");
        p.begins(1_000_000, false, false);
        assert_eq!(told(5_100_000).as_deref(), Some("4.1 s ago and HAS NOT COME BACK"));
        p.is_back(3_003_000);
        assert_eq!(told(5_100_000).as_deref(), Some("4.1 s ago and came back after 2003 ms"));
        p.begins(6_000_000, false, false);
        assert_eq!(told(6_500_000).as_deref(), Some("0.5 s ago and HAS NOT COME BACK"), "that was the one before");
        p.is_back(6_000_000);
        assert_eq!(told(6_500_000).as_deref(), Some("0.5 s ago and came back after 0 ms"), "one that takes no time is back as well");
    }

    #[test]
    fn the_report_says_who_makes_pictures_at_the_last_present() {
        let who = [(false, false), (false, true), (true, false), (true, true)].map(|(through, makes)| {
            let p = Presents::NEW;
            p.begins(1, through, makes);
            p.told(1).split(", ").nth(1).unwrap().to_owned()
        });
        let said = [
            "without generated pictures",
            "with pictures generated without Streamline",
            "through Streamline and without generated pictures",
            "through Streamline and with its generated pictures",
        ];
        assert_eq!(who, said);
    }
}
