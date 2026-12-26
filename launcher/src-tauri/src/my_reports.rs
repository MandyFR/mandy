//! The reports this player sent, and where the team is with each. The launcher keeps their numbers beside its config and asks
//! the relay by them, and by nothing else (`tools/live-count/README.md`, `/v1/followed`); a player who sent none asks for
//! nothing. What it answers is what the team's Discord shows to everybody.
//!
//! It is of no use to the game, so it stays out of its way: a few seconds at most, and a relay that is away is not told of.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};

use crate::{address_book, live_count, settings, updater};

/// At the relay.
const PATH: &str = "v1/followed";
/// Beside the launcher's config.
const FILE: &str = "my-reports.json";
/// The last ones: the relay is asked for twenty at most.
const MOST: usize = 20;
/// Never two questions closer than this.
const ASK_EVERY: Duration = Duration::from_secs(60);
const TIMEOUT: Duration = Duration::from_secs(8);
/// Twenty answers of 1,500 characters, each of them escaped.
const MAX_ANSWER: u64 = 256 * 1024;
/// What is kept of the player's words, to tell one report from another, and of an answer.
const MAX_WORDS: usize = 120;
const MAX_SAID: usize = 2_000;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// The team has it and searches for the cause.
    #[default]
    Looking,
    /// It is being corrected.
    Dev,
    /// It is, in [`Mine::version`].
    Fixed,
    /// There was nothing to correct: the answer says what to do.
    Answered,
}

impl State {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "looking" => Self::Looking,
            "dev" => Self::Dev,
            "fixed" => Self::Fixed,
            "answered" => Self::Answered,
            _ => return None,
        })
    }
}

/// A report the player sent.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Mine {
    pub number: u64,
    /// In seconds since 1970.
    pub sent_at: u64,
    /// The start of what the player wrote.
    pub about: String,
    pub crash: bool,
    pub state: State,
    /// The version the correction comes with, once there is one.
    pub version: String,
    pub answer: String,
    /// The team did something of it since the player last looked.
    pub news: bool,
}

/// One writer of [`FILE`] at a time.
static KEPT: Mutex<()> = Mutex::new(());

fn path(base: &Path) -> PathBuf {
    base.join(FILE)
}

fn load(base: &Path) -> Vec<Mine> {
    fs::read(path(base)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

fn save(base: &Path, mine: &[Mine]) -> Result<()> {
    settings::atomic_write(&path(base), &serde_json::to_vec(mine)?)
}

/// `text` in `most` characters.
fn short(text: &str, most: usize) -> String {
    let mut short: String = text.trim().chars().take(most).collect();
    if text.trim().chars().nth(most).is_some() {
        short.push('…');
    }
    short
}

/// Report `number` arrived: it is the newest.
pub fn sent(base: &Path, number: u64, said: &str, crash: bool, now: u64) {
    let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let mut mine = load(base);
    mine.retain(|report| report.number != number);
    let about = short(&said.split_whitespace().collect::<Vec<_>>().join(" "), MAX_WORDS);
    mine.insert(0, Mine { number, sent_at: now, about, crash, ..Mine::default() });
    mine.truncate(MOST);
    // (Not kept: the player still has the number they were just shown.)
    let _ = save(base, &mine);
}

/// The player's reports, the newest first; with `ask`, as the relay knows them now.
pub fn mine(base: &Path, ask: bool) -> Vec<Mine> {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    if ask && let Some(relay) = address_book::relay(PATH).filter(|_| live_count::released()) {
        asked(&LAST, base, &relay, Instant::now());
    }
    load(base)
}

/// Asks `relay` about them, unless it was asked less than [`ASK_EVERY`] before `at` or there is nothing to ask of.
fn asked(last: &Mutex<Option<Instant>>, base: &Path, relay: &str, at: Instant) {
    let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
    let numbers: Vec<String> = load(base).iter().take(MOST).map(|report| report.number.to_string()).collect();
    if numbers.is_empty() || last.is_some_and(|before| at.saturating_duration_since(before) < ASK_EVERY) {
        return;
    }
    *last = Some(at);
    if let Ok(told) = question(relay, &numbers.join(",")) {
        let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let mut mine = load(base);
        if update(&mut mine, &told) {
            let _ = save(base, &mine);
        }
    }
}

/// The player looked at them: nothing in them is new any more.
pub fn seen(base: &Path) {
    let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let mut mine = load(base);
    if mine.iter().any(|report| report.news) {
        mine.iter_mut().for_each(|report| report.news = false);
        let _ = save(base, &mine);
    }
}

/// What the relay says of a report.
#[derive(Debug, Deserialize)]
struct Told {
    number: u64,
    state: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    answer: String,
}

/// Whether `told` changed anything in `mine`.
fn update(mine: &mut [Mine], told: &[Told]) -> bool {
    let mut changed = false;
    for told in told {
        let Some(report) = mine.iter_mut().find(|report| report.number == told.number) else { continue };
        // A state this launcher does not know: a later one does.
        let Some(state) = State::named(&told.state) else { continue };
        let answer = short(&told.answer.replace("\r\n", "\n"), MAX_SAID);
        let version = if is_version(&told.version) { told.version.clone() } else { String::new() };
        if (report.state, &report.version, &report.answer) != (state, &version, &answer) {
            (report.state, report.version, report.answer, report.news) = (state, version, answer, true);
            changed = true;
        }
    }
    changed
}

/// `2.2.2`: what the page says is a version's number, and nothing else.
fn is_version(text: &str) -> bool {
    text.len() <= 9 && text.split('.').count() == 3 && text.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn question(relay: &str, numbers: &str) -> Result<Vec<Told>> {
    // The tests have a relay of their own.
    ensure!(!cfg!(test) || relay.starts_with("http://127.0.0.1:"), "a test reached for {relay}");
    #[derive(Deserialize)]
    struct Answer {
        reports: Vec<Told>,
    }
    let answer = Client::builder()
        .connect_timeout(TIMEOUT)
        .timeout(TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(updater::user_agent())
        .build()?
        .get(format!("{relay}?n={numbers}"))
        .send()?;
    ensure!(answer.status().as_u16() == 200, "HTTP {}", answer.status());
    let mut bytes = Vec::new();
    answer.take(MAX_ANSWER + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_ANSWER, "too long an answer");
    Ok(serde_json::from_slice::<Answer>(&bytes)?.reports)
}

#[cfg(test)]
mod tests {
    use super::*;
    use live_count::fake::{ok, relay};

    #[test]
    fn a_report_is_kept_with_the_start_of_its_words_and_twenty_of_them() {
        let base = tempfile::tempdir().unwrap();
        assert_eq!(mine(base.path(), true), []);
        sent(base.path(), 16, " driving \n at night ", false, 5);
        assert_eq!(mine(base.path(), false), [Mine { number: 16, sent_at: 5, about: "driving at night".into(), ..Mine::default() }]);
        sent(base.path(), 17, &"é".repeat(300), true, 6);
        let now = mine(base.path(), false);
        assert_eq!((now[0].number, now[0].about.chars().count(), now[0].crash), (17, MAX_WORDS + 1, true));
        for number in 20..50 {
            sent(base.path(), number, "", false, number);
        }
        let now = mine(base.path(), false);
        assert_eq!((now.len(), now[0].number, now[MOST - 1].number), (MOST, 49, 30));
        fs::write(path(base.path()), "{broken").unwrap();
        assert_eq!(mine(base.path(), false), []);
    }

    #[test]
    fn the_relay_is_asked_by_the_numbers_alone_once_a_minute_and_what_is_new_stands_out_until_seen() {
        let base = tempfile::tempdir().unwrap();
        let (last, start) = (Mutex::new(None), Instant::now());
        let told = r#"{"reports":[{"number":16,"state":"fixed","version":"2.2.2","answer":"Fixed in **2.2.2**.\r\nThanks"},{"number":17,"state":"looking","answer":""},{"number":18,"state":"later","answer":"?"},{"number":99,"state":"dev","answer":""}]}"#;
        let (address, server) = relay("/v1/followed", &[&ok(told), &ok(told)]);
        // Nothing sent, nothing asked: the relay would be waiting for that question.
        asked(&last, base.path(), address, start);
        for number in [16, 17, 18] {
            sent(base.path(), number, "x", false, 5);
        }
        asked(&last, base.path(), address, start);
        let now = load(base.path());
        assert_eq!(now.iter().map(|r| (r.number, r.state, r.news)).collect::<Vec<_>>(), [(18, State::Looking, false), (17, State::Looking, false), (16, State::Fixed, true)]);
        assert_eq!((now[2].version.as_str(), now[2].answer.as_str()), ("2.2.2", "Fixed in **2.2.2**.\nThanks"));
        assert!(is_version("10.0.12") && ["", "2.2", "2.2.x", "2..2", "2.2.2.2", "<b>.1.1", "1111.11.111"].iter().all(|odd| !is_version(odd)));
        seen(base.path());
        assert!(load(base.path()).iter().all(|report| !report.news));
        asked(&last, base.path(), address, start + ASK_EVERY / 2);
        asked(&last, base.path(), address, start + ASK_EVERY);
        assert!(load(base.path()).iter().all(|report| !report.news), "said again, it is not new");
        let questions = server.join().unwrap();
        assert_eq!(questions.len(), 2);
        for question in questions {
            assert!(question.starts_with("GET /v1/followed?n=18,17,16 HTTP/1.1\r\n"), "{question}");
            assert!(question.ends_with("\r\n\r\n"), "nothing else: {question}");
        }
    }

    #[test]
    fn a_relay_that_is_away_or_says_something_else_changes_nothing() {
        let base = tempfile::tempdir().unwrap();
        sent(base.path(), 16, "x", false, 5);
        let before = load(base.path());
        for answer in ["HTTP/1.1 503 Away\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(), ok("<html>"), ok(r#"{"reports":[{"number":-1}]}"#)] {
            let (address, server) = relay("/v1/followed", &[&answer]);
            asked(&Mutex::new(None), base.path(), address, Instant::now());
            server.join().unwrap();
            assert_eq!(load(base.path()), before, "{answer}");
        }
        assert!(question("https://relay.example/v1/followed", "16").unwrap_err().to_string().starts_with("a test reached for"));
    }
}
