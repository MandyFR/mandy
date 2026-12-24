//! How much of the card's memory the last game took, beside what Windows gave it: SETTINGS shows it, and says which
//! setting to lower when the game asked for more than there was.
//!
//! leonida.exe already says both every few seconds in its log (leonida-gpu host.rs, `card_memory_line`: "card memory,
//! the system's count: ..."), which the launcher reads as it reads every line of a game. So nothing is added to the
//! game: the launcher keeps the tightest moment of the game in its own record (stats.rs `video_memory`), with the card
//! and the settings it was measured with. It stays on this PC.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    config::Config,
    settings::{self, Values},
};

/// The tightest moment of a game, and what it was played with.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VideoMemory {
    pub gpu: String,
    pub driver: String,
    /// In use, and what Windows let the game have, at the same moment: the one where the first was the largest share of
    /// the second (both move during a game).
    pub used_mb: u64,
    pub budget_mb: u64,
    /// How many times the game said its figures, and how many of those over its budget.
    pub samples: u32,
    pub over: u32,
    /// When that game was last measured, in seconds since 1970.
    pub at: u64,
    /// The settings that decide it ([`KEYS`]), as they were: the window compares them with those of now. A setting that
    /// is not in settings.ini is not here.
    pub settings: Values,
}

impl VideoMemory {
    /// Whether `used` of `budget` is a tighter moment than the one kept.
    fn tighter(&self, used: u64, budget: u64) -> bool {
        u128::from(used) * u128::from(self.budget_mb) > u128::from(self.used_mb) * u128::from(budget)
    }
}

/// The settings.ini keys that change how much memory a game takes.
const KEYS: &[&str] = &[
    "picture_preset",
    "upscaler",
    "upscaler_mode",
    "texture_detail",
    "frame_generation",
    "frame_generator",
    "neural_rendering",
    "dlss_rr",
];

/// A game says something of itself once it has run about a minute: the figures of its first menus and of its loading are
/// far under what it takes once in the world, and would pass for the whole game.
const ENOUGH: u32 = 12;
/// The record is written again at most this often during a game (and at its end).
const SAVE_EVERY: Duration = Duration::from_secs(30);

/// `(in use, budget)` in MB from the game's line; `None` for any other line.
pub fn parse(text: &str) -> Option<(u64, u64)> {
    let (_, rest) = text.split_once("card memory, the system's count: the card's own in use ")?;
    let (used, rest) = rest.split_once(" MB of a budget of ")?;
    let (budget, _) = rest.split_once(" MB")?;
    let (used, budget) = (used.parse().ok()?, budget.parse().ok()?);
    (budget > 0).then_some((used, budget))
}

/// One game's measure as its lines come.
#[derive(Debug, Default)]
pub struct Watch {
    /// The launch options among the settings that count, given on the command line: the same for the whole game.
    launch: Values,
    data_dir: PathBuf,
    now: VideoMemory,
    saved: Option<Instant>,
}

impl Watch {
    pub fn new(config: &Config) -> Self {
        let options = &config.launch;
        let mut launch = Values::from([
            ("console".to_owned(), options.console.clone()),
            ("resolution".to_owned(), options.resolution.clone()),
        ]);
        for (key, budget) in [("streamBudget", options.stream_budget), ("cardBudget", options.card_budget)] {
            if let Some(mb) = budget {
                launch.insert(key.to_owned(), mb.to_string());
            }
        }
        Self { launch, data_dir: config.paths.data_dir.clone(), ..Self::default() }
    }

    /// The settings the game runs with now: its own menu (F1) writes settings.ini while it runs. `None` when the file
    /// cannot be read now.
    fn settings(&self) -> Option<Values> {
        let saved = settings::load(&self.data_dir).ok()?;
        let mut all = self.launch.clone();
        all.extend(saved.into_iter().filter(|(key, _)| key == "resolution" || KEYS.contains(&key.as_str())));
        Some(all)
    }

    /// Takes in the game's figures of now. Gives the measure to record when it is time to: the game has run long enough
    /// ([`ENOUGH`]), and the record was not written a moment ago ([`SAVE_EVERY`]).
    pub fn take(&mut self, (used, budget): (u64, u64), at: Instant, unix: u64) -> Option<VideoMemory> {
        let settings = self.settings().unwrap_or_else(|| self.now.settings.clone());
        if self.now.samples == 0 || settings != self.now.settings {
            // Changed during the game: what was measured before is not of these settings.
            self.now = VideoMemory { settings, budget_mb: 1, ..VideoMemory::default() };
            self.saved = None;
        }
        self.now.samples = self.now.samples.saturating_add(1);
        self.now.over = self.now.over.saturating_add(u32::from(used > budget));
        self.now.at = unix;
        if self.now.tighter(used, budget) {
            (self.now.used_mb, self.now.budget_mb) = (used, budget);
        }
        let due = self.saved.is_none_or(|saved| at.duration_since(saved) >= SAVE_EVERY);
        (due && self.now.samples >= ENOUGH).then(|| {
            self.saved = Some(at);
            self.now.clone()
        })
    }

    /// The whole game's measure at its end; `None` for one too short.
    pub fn end(&self) -> Option<VideoMemory> {
        (self.now.samples >= ENOUGH).then(|| self.now.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = "2026-12-22T03:47:00.848271Z  INFO leonida_gpu::host:   card memory, the system's count: the \
                        card's own in use 7221 MB of a budget of 7108 MB, the PC's shared with the card in use 1056 MB \
                        of 23317 MB";

    #[test]
    fn the_games_line_gives_the_use_and_the_budget() {
        assert_eq!(parse(LINE), Some((7221, 7108)));
        for other in [
            "",
            "card memory margin: none",
            "  card memory, the system's count: the card's own in use lots MB of a budget of 5 MB",
            "  card memory, the system's count: the card's own in use 5 MB of a budget of 0 MB, x",
            "  card memory, the system's count: the card's own in use 5",
        ] {
            assert_eq!(parse(other), None, "{other}");
        }
    }

    /// The words this reads are the game's own: its source is read, so that one changed without the other is seen here.
    #[test]
    fn the_words_are_the_games() {
        let host = include_str!("../../../crates/leonida-gpu/src/host.rs");
        let at = host.find("fn card_memory_line(").expect("card_memory_line in leonida-gpu host.rs");
        let body: String = host[at..].chars().filter(|&c| c != '\r').take(600).collect();
        assert!(
            body.contains("card memory, the system's count: the card's own in use {} MB of a budget of {} MB, the PC's"),
            "{body}"
        );
        assert!(body.contains("own[1] >> 20,\n        own[0] >> 20,"), "in use, then the budget: {body}");
    }

    fn watch(ini: &str) -> (tempfile::TempDir, Watch) {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.paths.data_dir = dir.path().to_owned();
        config.launch.console = "series-x".into();
        config.launch.card_budget = Some(6000);
        write(&dir, ini);
        let watch = Watch::new(&config);
        (dir, watch)
    }

    fn write(dir: &tempfile::TempDir, ini: &str) {
        let path = settings::path(dir.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, ini).unwrap();
    }

    #[test]
    fn a_game_keeps_its_tightest_moment_and_how_often_it_was_over() {
        let (_dir, mut watch) = watch("[picture]\nupscaler = dlss\ntexture_detail = 1 level down\ngamma = 18\n");
        let start = Instant::now();
        let after = |s: u64| start + Duration::from_secs(s);
        for i in 0..11 {
            assert!(watch.take((1800, 7180), after(i * 5), 100 + i).is_none(), "too early to say");
        }
        assert!(watch.end().is_none(), "a game of less than a minute says nothing");
        let first = watch.take((6220, 7022), after(55), 200).unwrap();
        assert_eq!((first.used_mb, first.budget_mb, first.samples, first.over), (6220, 7022, 12, 0));
        // More in use than at any other moment, but of a larger budget: not the tightest.
        for (i, figures) in [(7221, 7108), (7291, 6757), (7300, 7100)].into_iter().enumerate() {
            assert!(watch.take(figures, after(60 + i as u64 * 5), 300).is_none(), "written a moment ago");
        }
        let later = watch.take((7000, 7100), after(86), 400).unwrap();
        assert_eq!((later.used_mb, later.budget_mb, later.samples, later.over, later.at), (7291, 6757, 16, 3, 400));
        assert_eq!(
            later.settings,
            Values::from(
                [
                    ("cardBudget", "6000"),
                    ("console", "series-x"),
                    ("resolution", "default"),
                    ("texture_detail", "1 level down"),
                    ("upscaler", "dlss"),
                ]
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
            ),
            "the settings that count, and only those"
        );
        assert_eq!(watch.end().unwrap(), later);
    }

    #[test]
    fn settings_changed_in_the_game_start_a_new_measure() {
        let (dir, mut watch) = watch("[picture]\nupscaler_mode = quality\n");
        let start = Instant::now();
        for i in 0..12 {
            watch.take((7500, 7000), start + Duration::from_secs(i * 5), i);
        }
        assert_eq!(watch.end().unwrap().over, 12);
        write(&dir, "[picture]\nupscaler_mode = performance\nresolution = 1920x1080\n");
        assert!(watch.take((6000, 7000), start + Duration::from_secs(60), 60).is_none());
        assert!(watch.end().is_none(), "the older settings' figures are not the last game's");
        for i in 0..11 {
            watch.take((6000 + i, 7000), start + Duration::from_secs(65 + i * 5), 70);
        }
        let end = watch.end().unwrap();
        assert_eq!((end.used_mb, end.over, end.samples), (6010, 0, 12));
        assert_eq!(end.settings["upscaler_mode"], "performance");
        assert_eq!(end.settings["resolution"], "1920x1080", "the file's, where the game's menu writes it");
    }
}
