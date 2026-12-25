//! How many people play, by version: while a game runs, the launcher tells a relay of the team its version, every ten
//! minutes. `tools/live-count/README.md` has the relay and the format.
//!
//! Sent: the version, and the day the relay answered last time (so that a player is counted once a day). Nothing else:
//! no name, no number for the player or this installation, nothing about the PC. The player turns it off in SETTINGS ›
//! Launcher (config.rs `count_plays`), and it never runs in a development build or without a relay, whose address comes
//! with the places the launcher is built with (`address_book::relay`).
//!
//! The other way, the PLAY page asks the relay how many are in game now ([`now`]): a request that says nothing, every five
//! minutes at most while the page is in view, and never for a player who does not count their own games.
//!
//! It is of no use to the game or the player, so it stays out of their way: a thread of its own, five seconds at most,
//! no second try, and a failure is not even logged.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use reqwest::blocking::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};

use crate::{address_book, message, settings, stats, updater};

/// At the relay.
const PATH: &str = "v1/play";
/// How many are in game, which it says to anybody.
const PLAYING_NOW: &str = "v1/now";

/// What is kept between two sends, beside the launcher's config.
const FILE: &str = "live-count.json";
/// Never two sends closer than this, in seconds, whatever restarted in between.
const EVERY: u64 = 10 * 60;
const TIMEOUT: Duration = Duration::from_secs(5);
/// `{"day":"2026-12-22"}` and some room.
const MAX_ANSWER: u64 = 256;
/// `{"playing":31, …}`: the players of each day of the last months come with it.
const MAX_NOW: u64 = 16 * 1024;
/// Never two questions closer than this.
const ASK_EVERY: Duration = Duration::from_secs(5 * 60);
/// More than ever play a game at once: a number that is not a count.
const TOO_MANY: u64 = 10_000_000;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Kept {
    /// The day the relay last counted this launcher under, as it answered it.
    #[serde(skip_serializing_if = "Option::is_none")]
    day: Option<String>,
    /// When the last message left, sent or not, in seconds since 1970.
    sent_at: u64,
}

#[derive(Serialize)]
struct Play<'a> {
    v: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    last: Option<&'a str>,
}

#[derive(Deserialize)]
struct Answer {
    day: String,
}

/// One writer of [`FILE`] at a time: the game's lines and the thread that waits for the answer.
static KEPT: Mutex<()> = Mutex::new(());

/// There is a relay for this launcher to tell, and it is a released one: the switch is shown.
pub fn available() -> bool {
    address_book::relay(PATH).is_some() && released()
}

/// This is a player's launcher: not a test, nor one that runs from where cargo built it, optimized or not. Only such a
/// one writes to the team's relay (here and in `report.rs`).
pub fn released() -> bool {
    static RELEASED: OnceLock<bool> = OnceLock::new();
    *RELEASED.get_or_init(|| {
        !cfg!(any(test, debug_assertions)) && !std::env::current_exe().is_ok_and(|exe| built_here(&exe))
    })
}

/// Whether `exe` is where cargo puts what it builds: a developer's launcher, not a player's.
fn built_here(exe: &Path) -> bool {
    exe.ancestors().any(|dir| dir.join("CACHEDIR.TAG").is_file() || dir.join(".leonida-root").is_file())
}

/// Tells the relay about the game that is running, when it is time to. Called with each report of the game (every few
/// seconds): it returns at once.
pub fn playing(base: &Path) {
    if let Some(relay) = address_book::relay(PATH).filter(|_| released()) {
        let _ = tell(base, relay, updater::CURRENT_VERSION, stats::now());
    }
}

/// [`playing`] at `now` to `relay`; the thread that sends, or `None` when it is not time or the player turned it off.
fn tell(base: &Path, relay: String, version: &'static str, now: u64) -> Option<thread::JoinHandle<()>> {
    let last = {
        let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let mut kept = load(base);
        // A clock set back by a lot is a new start, not a wait of years.
        if now.abs_diff(kept.sent_at) < EVERY || !wanted(base) {
            return None;
        }
        // Written first: a message that cannot be noted could be sent again at once.
        kept.sent_at = now;
        save(base, &kept).ok()?;
        kept.day
    };
    let base = base.to_owned();
    Some(thread::spawn(move || {
        let Ok(day) = send(&relay, version, last.as_deref()) else { return };
        let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let _ = save(&base, &Kept { day: Some(day), ..load(&base) });
    }))
}

/// How many people are in game now; `None` when nobody says, or for a player who does not count their games.
pub fn now(base: &Path) -> Option<u64> {
    static LAST: Asked = Mutex::new(None);
    asked(&LAST, base, &address_book::relay(PLAYING_NOW).filter(|_| released())?, Instant::now())
}

/// When the relay was last asked, and what it said.
type Asked = Mutex<Option<(Instant, Option<u64>)>>;

/// [`now`] at `at`: what the relay said less than [`ASK_EVERY`] ago, nothing included, else what it says.
fn asked(last: &Asked, base: &Path, relay: &str, at: Instant) -> Option<u64> {
    if !wanted(base) {
        return None;
    }
    let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, said)) = last.filter(|(before, _)| at.saturating_duration_since(*before) < ASK_EVERY) {
        return said;
    }
    let said = ask(relay).ok();
    *last = Some((at, said));
    said
}

fn ask(relay: &str) -> Result<u64> {
    #[derive(Deserialize)]
    struct Now {
        playing: u64,
    }
    let bytes = answer(client(relay)?.get(relay), MAX_NOW)?;
    let Now { playing } = serde_json::from_slice(&bytes)?;
    ensure!(playing < TOO_MANY, "{playing} is no count");
    Ok(playing)
}

/// The player's choice as it is saved now, on unless it says no: turned off during a game, the next message is not sent.
fn wanted(base: &Path) -> bool {
    match fs::read(base.join("launcher-config.json")) {
        Ok(bytes) => serde_json::from_slice::<serde_json::Value>(settings::without_bom(&bytes))
            .is_ok_and(|config| config.get("countPlays").is_none_or(|on| *on == serde_json::Value::Bool(true))),
        // Nothing saved yet: the default.
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

fn path(base: &Path) -> PathBuf {
    base.join(FILE)
}

fn load(base: &Path) -> Kept {
    let kept: Kept =
        fs::read(path(base)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    Kept { day: kept.day.filter(|day| message::parse_day(day).is_some()), ..kept }
}

fn save(base: &Path, kept: &Kept) -> Result<()> {
    settings::atomic_write(&path(base), &serde_json::to_vec(kept)?)
}

/// What asks `relay`. No redirect is followed.
fn client(relay: &str) -> Result<Client> {
    // The tests have a relay of their own: a mistake in one of them must not count a player.
    ensure!(!cfg!(test) || relay.starts_with("http://127.0.0.1:"), "a test reached for {relay}");
    let client = Client::builder().connect_timeout(TIMEOUT).timeout(TIMEOUT).redirect(reqwest::redirect::Policy::none());
    Ok(client.user_agent(updater::user_agent()).build()?)
}

/// The answer to `asked`, of `most` bytes at most.
fn answer(asked: RequestBuilder, most: u64) -> Result<Vec<u8>> {
    let answer = asked.send()?;
    ensure!(answer.status().as_u16() == 200, "HTTP {}", answer.status());
    let mut bytes = Vec::new();
    answer.take(most + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= most, "too long an answer");
    Ok(bytes)
}

/// One message to `relay`, and the day it answers.
fn send(relay: &str, version: &str, last: Option<&str>) -> Result<String> {
    let message = client(relay)?
        .post(relay)
        .header("Content-Type", "application/json")
        .body(serde_json::to_vec(&Play { v: version, last })?);
    let bytes = answer(message, MAX_ANSWER)?;
    let Answer { day } = serde_json::from_slice(&bytes)?;
    ensure!(message::parse_day(&day).is_some(), "not a day");
    Ok(day)
}

/// The relay of the tests, here and in `report.rs`.
#[cfg(test)]
pub(crate) mod fake {
    use std::{
        io::{Read, Write},
        thread,
    };

    /// A relay on this PC that answers `answers` in turn at `path` and gives the requests it was sent.
    pub fn relay(path: &str, answers: &[&str]) -> (&'static str, thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}{path}", listener.local_addr().unwrap());
        let answers: Vec<String> = answers.iter().map(|&a| a.to_owned()).collect();
        let server = thread::spawn(move || {
            answers
                .into_iter()
                .map(|answer| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut asked = Vec::new();
                    let mut buffer = [0u8; 1024];
                    // The headers, then as many bytes as they say.
                    loop {
                        let n = stream.read(&mut buffer).unwrap();
                        asked.extend_from_slice(&buffer[..n]);
                        let text = String::from_utf8_lossy(&asked).to_ascii_lowercase();
                        let whole = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                            // (A question has no body, and does not say so.)
                            let length = head.lines().find_map(|l| l.strip_prefix("content-length: "));
                            body.len() >= length.map_or(0, |length| length.parse::<usize>().unwrap())
                        });
                        if whole || n == 0 {
                            break;
                        }
                    }
                    let _ = stream.write_all(answer.as_bytes());
                    String::from_utf8(asked).unwrap()
                })
                .collect()
        });
        (Box::leak(address.into_boxed_str()), server)
    }

    pub fn ok(body: &str) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fake::ok;

    const NOW: u64 = 1_797_940_800;

    fn relay(answers: &[&str]) -> (&'static str, thread::JoinHandle<Vec<String>>) {
        fake::relay("/v1/play", answers)
    }

    /// `tell`, waited for; whether a message left.
    fn told(base: &Path, relay: &str, now: u64) -> bool {
        tell(base, relay.to_owned(), "2.2.0", now).map(|sent| sent.join().unwrap()).is_some()
    }

    #[test]
    fn the_message_is_the_version_and_the_last_day_and_nothing_else() {
        let base = tempfile::tempdir().unwrap();
        let (address, server) = relay(&[&ok(r#"{"day":"2026-12-22"}"#), &ok(r#"{"day":"2026-12-23"}"#)]);
        assert!(told(base.path(), address, NOW));
        assert!(told(base.path(), address, NOW + EVERY));
        let asked = server.join().unwrap();
        for (text, body) in asked.iter().zip([r#"{"v":"2.2.0"}"#, r#"{"v":"2.2.0","last":"2026-12-22"}"#]) {
            let (head, sent) = text.split_once("\r\n\r\n").unwrap();
            assert_eq!(sent, body);
            let mut lines: Vec<String> = head.lines().map(str::to_ascii_lowercase).collect();
            assert_eq!(lines.remove(0), "post /v1/play http/1.1");
            lines.sort();
            let host = address.trim_start_matches("http://").trim_end_matches("/v1/play");
            assert_eq!(
                lines,
                [
                    "accept: */*".to_owned(),
                    format!("content-length: {}", body.len()),
                    "content-type: application/json".to_owned(),
                    format!("host: {host}"),
                    format!("user-agent: {}", updater::user_agent().to_ascii_lowercase()),
                ]
            );
        }
        assert_eq!(load(base.path()), Kept { day: Some("2026-12-23".into()), sent_at: NOW + EVERY });
    }

    #[test]
    fn never_two_messages_within_ten_minutes_even_after_a_restart() {
        let base = tempfile::tempdir().unwrap();
        // Refused, and nobody there: a message that failed counts, it is not sent again.
        let (address, server) = relay(&["HTTP/1.1 429 Too Many\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"]);
        assert!(told(base.path(), address, NOW));
        assert_eq!(server.join().unwrap().len(), 1);
        for later in [0, 1, EVERY - 1] {
            assert!(!told(base.path(), address, NOW + later), "{later} s later");
        }
        // Everything that lasts is in the file: this is what another launcher, or the next game, reads.
        assert_eq!(load(base.path()), Kept { day: None, sent_at: NOW });
        assert!(told(base.path(), "http://127.0.0.1:9/v1/play", NOW + EVERY), "tried, with no relay there");
        assert!(!told(base.path(), address, NOW + EVERY + 5));
        // The clock put right by a few seconds, then set back by a day.
        assert!(!told(base.path(), address, NOW + EVERY - 3));
        assert!(told(base.path(), "http://127.0.0.1:9/v1/play", NOW - 86_400));
    }

    #[test]
    fn a_doubtful_answer_keeps_the_day_there_was() {
        let long = format!(r#"{{"day":"2026-12-24","more":"{}"}}"#, "x".repeat(400));
        let moved = "HTTP/1.1 307 Moved\r\nLocation: http://127.0.0.1:9/elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let answers = [
            ok(r#"{"day":"2026-12-22"}"#),
            ok(r#"{"day":"2026-02-31"}"#),
            ok(r#"{"day":"22/12/2026"}"#),
            ok(r#"{"day":"2026-12-24T00:00:00Z"}"#),
            ok(r#"{"day":5}"#),
            ok("<html>"),
            ok(""),
            ok(&long),
            "HTTP/1.1 500 Oops\r\nContent-Length: 20\r\nConnection: close\r\n\r\n{\"day\":\"2026-12-24\"}".to_owned(),
            moved.to_owned(),
        ];
        let base = tempfile::tempdir().unwrap();
        let (address, server) = relay(&answers.iter().map(String::as_str).collect::<Vec<_>>());
        for i in 0..answers.len() as u64 {
            assert!(told(base.path(), address, NOW + i * EVERY));
            assert_eq!(load(base.path()).day.as_deref(), Some("2026-12-22"), "answer {i}");
        }
        assert_eq!(server.join().unwrap().len(), answers.len());
        // A day written by hand that is not one is not sent.
        fs::write(path(base.path()), r#"{"day":"<script>","sentAt":3}"#).unwrap();
        assert_eq!(load(base.path()), Kept { day: None, sent_at: 3 });
    }

    #[test]
    fn turned_off_nothing_is_sent_nor_kept() {
        let base = tempfile::tempdir().unwrap();
        let config = base.path().join("launcher-config.json");
        let nobody = "http://127.0.0.1:9/v1/play";
        for off in [r#"{"countPlays":false}"#, r#"{"countPlays":"yes"}"#, "not json"] {
            fs::write(&config, off).unwrap();
            assert!(!told(base.path(), nobody, NOW), "{off}");
        }
        assert!(!path(base.path()).exists());
        // On by default: an older launcher's config, and one that says so.
        fs::write(&config, r#"{"language":"fr"}"#).unwrap();
        assert!(told(base.path(), nobody, NOW));
        fs::write(&config, r#"{"countPlays":true}"#).unwrap();
        assert!(told(base.path(), nobody, NOW + EVERY));
    }

    #[test]
    fn how_many_play_is_asked_every_five_minutes_and_says_nothing_of_the_player() {
        let base = tempfile::tempdir().unwrap();
        let more = format!(r#"{{"playing":1284,"today":5120,"everyone":9000,"since":"2026-12-25","days":[{}["2026-12-25",5120]]}}"#, r#"["2026-12-24",4096],"#.repeat(60));
        let (address, server) = fake::relay("/v1/now", &[&ok(&more), &ok(r#"{"playing":0}"#)]);
        let (last, start) = (Asked::default(), Instant::now());
        let at = |seconds: u64| asked(&last, base.path(), address, start + Duration::from_secs(seconds));
        assert_eq!([at(0), at(1), at(299)], [Some(1284); 3]);
        assert_eq!([at(300), at(599)], [Some(0); 2]);
        let questions = server.join().unwrap();
        assert_eq!(questions.len(), 2);
        let head: Vec<String> = questions[0].trim_end().lines().map(str::to_ascii_lowercase).collect();
        assert_eq!(head[0], "get /v1/now http/1.1");
        assert!(head[1..].iter().all(|line| ["accept: */*", "host: 127.0.0.1", "user-agent: "].iter().any(|say| line.starts_with(say))), "{head:?}");
        assert!(!path(base.path()).exists(), "nothing is kept");
    }

    #[test]
    fn without_a_good_answer_nobody_is_said_to_play_and_it_is_not_asked_again_at_once() {
        let base = tempfile::tempdir().unwrap();
        let answers = [
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
            ok("<html>"),
            ok(r#"{"playing":-1}"#),
            ok(r#"{"playing":"31"}"#),
            ok(r#"{"playing":99999999}"#),
            ok(r#"{"today":31}"#),
            ok(&format!(r#"{{"playing":31,"more":"{}"}}"#, "x".repeat(20_000))),
            ok(r#"{"playing":31}"#),
        ];
        let (address, server) = fake::relay("/v1/now", &answers.iter().map(String::as_str).collect::<Vec<_>>());
        let (last, start) = (Asked::default(), Instant::now());
        for (n, said) in [None, None, None, None, None, None, None, Some(31)].into_iter().enumerate() {
            let at = start + ASK_EVERY * n as u32;
            assert_eq!(asked(&last, base.path(), address, at), said, "answer {n}");
            assert_eq!(asked(&last, base.path(), address, at + Duration::from_secs(1)), said, "not asked again");
        }
        assert_eq!(server.join().unwrap().len(), answers.len());
        // Turned off: not asked, and what was said before is not shown.
        fs::write(base.path().join("launcher-config.json"), r#"{"countPlays":false}"#).unwrap();
        assert_eq!(asked(&last, base.path(), "http://127.0.0.1:9/v1/now", start), None);
    }

    #[test]
    fn without_a_relay_or_in_a_development_build_it_is_off() {
        assert!(!available(), "a test is a development build");
        #[cfg(not(feature = "real-places"))]
        assert_eq!(address_book::relay(PATH).as_deref(), Some("https://relay.example/v1/play"), "its one path (tools/live-count)");
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("release").join("Mandy.exe");
        assert!(!built_here(&exe));
        fs::write(dir.path().join("CACHEDIR.TAG"), "").unwrap();
        assert!(built_here(&exe));
        // Called as the game's lines call it: nothing is written.
        playing(dir.path());
        assert!(!path(dir.path()).exists());
        assert_eq!(now(dir.path()), None);
        #[cfg(not(feature = "real-places"))]
        assert_eq!(address_book::relay(PLAYING_NOW).as_deref(), Some("https://relay.example/v1/now"));
    }

    #[test]
    fn no_test_can_reach_the_teams_relay() {
        const RELAY: &str = "https://relay.example/v1/play";
        let error = send(RELAY, "2.2.0", None).unwrap_err();
        assert!(error.to_string().starts_with("a test reached for"), "{error}");
        assert!(ask("https://relay.example/v1/now").unwrap_err().to_string().starts_with("a test reached for"));
        // Nor through the thread a game starts.
        let base = tempfile::tempdir().unwrap();
        assert!(told(base.path(), RELAY, NOW));
        assert_eq!(load(base.path()), Kept { day: None, sent_at: NOW }, "nothing answered");
    }
}
