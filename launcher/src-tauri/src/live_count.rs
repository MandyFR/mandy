//! How many people play, by version: while a game runs, the launcher tells a relay of the team its version, every
//! hour, and that it is over when it ends. `tools/live-count/README.md` has the relay and the format.
//!
//! Sent: the version, how long until it sends again, and the day the relay answered last time (so that a player is counted
//! once a day). At the end of a game: how long ago the last of these was, nothing more. Nothing else: no name, no number for the player or this installation, nothing about the PC. The player turns it off in SETTINGS ›
//! Launcher (config.rs `count_plays`), and it never runs in a development build or without a relay, whose address comes
//! with the places the launcher is built with (`address_book::relay`).
//!
//! A player who turns it off is told of once, and nothing more of them ([`chosen`]): that somebody refused, without the
//! version, a day or anything that says who. The notice and the switch say so before. Who comes back is told of once too, so
//! that the relay has the number of those who still refuse. A refusal that did not get through goes at the next start.
//!
//! The other way, the PLAY page asks the relay how many are in game now ([`now`]): a request that says nothing, every five
//! minutes at most while the page is in view, and never for a player who does not count their own games.
//!
//! It is of no use to the game or the player, so it stays out of their way: a thread of its own, five seconds at most,
//! no second try but that one, and a failure is not even logged. A launcher that closes waits half a second at most for
//! the end of its game to leave ([`closing`]).

use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use reqwest::blocking::{Client, RequestBuilder};
use serde::{Deserialize, Serialize};

use crate::{address_book, message, settings, stats, updater};

/// At the relay.
const PATH: &str = "v1/play";
/// The game that was told of is over.
const STOP: &str = "v1/stop";
/// Who turned the count off, or on again.
const REFUSED: &str = "v1/refused";
/// How many are in game, which it says to anybody.
const PLAYING_NOW: &str = "v1/now";

/// What is kept between two sends, beside the launcher's config.
const FILE: &str = "live-count.json";
/// Never two sends closer than this, in minutes, whatever restarted in between, unless the relay asks for another wait
/// ([`Kept::every`]), within [`WAITS`]. Each says how long it stands for, and the relay counts the game as running until then.
const EVERY: u64 = 60;
/// After a game that ended, in seconds: one that does not get to start, again and again, is not told of each time.
const AFTER_ONE: u64 = 60;
const WAITS: std::ops::RangeInclusive<u64> = 10..=120;
const TIMEOUT: Duration = Duration::from_secs(5);
/// `{"day":"2026-12-22"}` and some room.
const MAX_ANSWER: u64 = 256;
/// `{"playing":31, …}`: the players of each day of the last months come with it.
const MAX_NOW: u64 = 16 * 1024;
/// What a refusal says of the launcher that sends it: its name, without the version it says everywhere else.
const NO_VERSION: &str = "Mandy-Launcher";
/// Never two questions closer than this. (Of a day's 100,000 questions the relay may answer, a third were this one when it was asked every five minutes.)
const ASK_EVERY: Duration = Duration::from_secs(30 * 60);
/// How long a launcher that closes, out of sight by then, waits for the end of its game to leave.
const AT_CLOSE: Duration = Duration::from_millis(500);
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
    /// What the relay knows of a player who turned the count off. None for who never did, and for who did in a launcher
    /// up to 2.2.1, which did not say that a refusal is counted: they are not told of.
    #[serde(skip_serializing_if = "Option::is_none")]
    refusal: Option<Refusal>,
    /// The wait the relay asked for with its last answer, in minutes.
    #[serde(skip_serializing_if = "Option::is_none")]
    every: Option<u64>,
    /// The minutes that the last message said it stands for, once the relay counted it, until the game's end is told.
    #[serde(skip_serializing_if = "Option::is_none")]
    stands: Option<u64>,
}

impl Kept {
    fn every(&self) -> u64 {
        self.every.filter(|minutes| WAITS.contains(minutes) && minutes % 10 == 0).unwrap_or(EVERY)
    }
}

/// Each step is told once in the life of this launcher, whatever the player does with the switch afterwards.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Refusal {
    /// The player refused, and the relay is still to be told.
    Due,
    /// The relay knows that somebody refused.
    Told,
    /// The player is counted again since, and the relay is still to be told.
    BackDue,
    /// It knows both.
    Back,
}

#[derive(Serialize)]
struct Play<'a> {
    v: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    last: Option<&'a str>,
    #[serde(rename = "for")]
    minutes: u64,
}

#[derive(Debug, Deserialize)]
struct Answer {
    day: String,
    #[serde(default)]
    every: Option<u64>,
}

/// One writer of [`FILE`] at a time: the game's lines and the thread that waits for the answer. It holds, by folder, the
/// last message of a game of this launcher, which closes once its thread is done. Never held during a send.
static KEPT: Mutex<BTreeMap<PathBuf, mpsc::Receiver<()>>> = Mutex::new(BTreeMap::new());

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
    let (last, minutes, done) = {
        let mut sent = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let mut kept = load(base);
        // A clock set back by a lot is a new start, not a wait of years.
        if now.abs_diff(kept.sent_at) < kept.every() * 60 || !wanted(base) {
            return None;
        }
        // Written first: a message that cannot be noted could be sent again at once.
        (kept.sent_at, kept.stands) = (now, None);
        save(base, &kept).ok()?;
        let (done, answered) = mpsc::channel::<()>();
        sent.insert(base.to_owned(), answered);
        (kept.day.clone(), kept.every(), done)
    };
    let base = base.to_owned();
    Some(thread::spawn(move || {
        // Dropped last, once the answer is noted or given up.
        let _done = done;
        let Ok(Answer { day, every }) = send(&relay, version, last.as_deref(), minutes) else { return };
        let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let _ = save(&base, &Kept { day: Some(day), every, stands: Some(minutes), ..load(&base) });
    }))
}

/// The game ended: the relay is told, if it counts that game still. Called once, as the game's process is gone.
pub fn ended(base: &Path) {
    if let Some(relay) = address_book::relay(STOP).filter(|_| released()) {
        let _ = tell_end(base, relay, stats::now());
    }
}

/// What the end of a game says.
#[derive(Serialize)]
struct End {
    stop: u64,
    #[serde(rename = "for")]
    minutes: u64,
}

/// [`ended`] at `now` to `relay`; the thread that sends, or `None` when nothing of this game stands there. A game that
/// dies before its message is answered has its end told by that thread once the answer is in.
fn tell_end(base: &Path, relay: String, now: u64) -> Option<thread::JoinHandle<()>> {
    let mut sent = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let on_its_way = sent.remove(base).filter(|answered| answered.try_recv() == Err(mpsc::TryRecvError::Empty));
    let ready = match on_its_way {
        Some(_) => None,
        None => Some(end_of(base, now)?),
    };
    let (done, over) = mpsc::channel::<()>();
    sent.insert(base.to_owned(), over);
    let base = base.to_owned();
    Some(thread::spawn(move || {
        let _done = done;
        let end = ready.or_else(|| {
            let _ = on_its_way?.recv();
            let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
            end_of(&base, now)
        });
        let Some(end) = end else { return };
        let _ = client(&relay).and_then(|client| {
            let message = client.post(&relay).header("Content-Type", "application/json").header("User-Agent", NO_VERSION);
            answer(message.body(serde_json::to_vec(&end)?), MAX_ANSWER)
        });
    }))
}

/// What is to be said now of the game that ended at `now`, noted as said; [`KEPT`] is held by the caller.
fn end_of(base: &Path, now: u64) -> Option<End> {
    let mut kept = load(base);
    let minutes = kept.stands.take()?;
    let stop = now.checked_sub(kept.sent_at).filter(|ago| *ago < minutes * 60)?;
    // The next game is told of as it starts, or a minute from now.
    kept.sent_at = (now + AFTER_ONE).saturating_sub(kept.every() * 60);
    save(base, &kept).ok()?;
    wanted(base).then_some(End { stop, minutes })
}

/// The launcher closes, its game over: the end is said if the thread that watches the game has not got to it, and waited
/// for, [`AT_CLOSE`] at most.
pub fn closing(base: &Path) {
    close(base, || address_book::relay(STOP).filter(|_| released()), stats::now(), AT_CLOSE);
}

/// [`closing`] at `now` to `relay`, back `within` at most: a lock or the disk can be as slow as the network, so all of it
/// is done in a thread of its own.
fn close(base: &Path, relay: impl FnOnce() -> Option<String> + Send + 'static, now: u64, within: Duration) {
    let until = Instant::now() + within;
    let (done, over) = mpsc::channel::<()>();
    let base = base.to_owned();
    thread::spawn(move || {
        let _done = done;
        // Nothing of a game of this launcher: what the file holds is another's, and is left alone.
        if !KEPT.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&base) {
            return;
        }
        let Some(relay) = relay() else { return };
        let _ = tell_end(&base, relay, now);
        // (Taken out first: the thread waited for needs the lock.)
        let last = KEPT.lock().unwrap_or_else(|e| e.into_inner()).remove(&base);
        if let Some(last) = last {
            let _ = last.recv();
        }
    });
    let _ = over.recv_timeout(until.saturating_duration_since(Instant::now()));
}

/// The player's choice was saved: `before`, and what it is `now`. One who refuses, or comes back, is told of once.
pub fn chosen(base: &Path, before: bool, now: bool) {
    if let Some(relay) = address_book::relay(REFUSED).filter(|_| released()) {
        note(base, before, now);
        let _ = tell_refusal(base, relay);
    }
}

/// At the launcher's start: a refusal that did not get through.
pub fn catch_up(base: &Path) {
    if let Some(relay) = address_book::relay(REFUSED).filter(|_| released()) {
        let _ = tell_refusal(base, relay);
    }
}

fn note(base: &Path, before: bool, now: bool) {
    if before == now {
        return;
    }
    let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let kept = load(base);
    let refusal = match (kept.refusal, now) {
        (None, false) => Some(Refusal::Due),
        // Nobody was told of it: there is nothing to take back.
        (Some(Refusal::Due), true) => None,
        (Some(Refusal::Told), true) => Some(Refusal::BackDue),
        (Some(Refusal::BackDue), false) => Some(Refusal::Told),
        (same, _) => same,
    };
    if refusal != kept.refusal {
        let _ = save(base, &Kept { refusal, ..kept });
    }
}

/// What the relay is still to be told: that somebody refused (true), or that one who did is back. Only what is still so:
/// the choice may have been changed by an older launcher, which notes nothing.
fn due(base: &Path) -> Option<bool> {
    let refused = match load(base).refusal? {
        Refusal::Due => true,
        Refusal::BackDue => false,
        Refusal::Told | Refusal::Back => return None,
    };
    (refused != wanted(base)).then_some(refused)
}

/// Tells `relay` what is due; the thread that does, or `None` when nothing is.
fn tell_refusal(base: &Path, relay: String) -> Option<thread::JoinHandle<()>> {
    /// One at a time: the switch turned twice in a row must not send the same thing twice.
    static ONE: Mutex<()> = Mutex::new(());
    due(base)?;
    let base = base.to_owned();
    Some(thread::spawn(move || {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        while let Some(refused) = due(&base) {
            if send_refusal(&relay, refused).and_then(|()| noted(&base, refused)).is_err() {
                return;
            }
        }
    }))
}

/// The relay was told. The player may have changed their mind while it was.
fn noted(base: &Path, refused: bool) -> Result<()> {
    let _one = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let kept = load(base);
    let refusal = match (refused, kept.refusal) {
        (true, None) => Refusal::BackDue,
        (true, _) => Refusal::Told,
        (false, _) => Refusal::Back,
    };
    save(base, &Kept { refusal: Some(refusal), ..kept })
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
pub fn wanted(base: &Path) -> bool {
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
fn send(relay: &str, version: &str, last: Option<&str>, minutes: u64) -> Result<Answer> {
    let message = client(relay)?
        .post(relay)
        .header("Content-Type", "application/json")
        .body(serde_json::to_vec(&Play { v: version, last, minutes })?);
    let bytes = answer(message, MAX_ANSWER)?;
    let said: Answer = serde_json::from_slice(&bytes)?;
    ensure!(message::parse_day(&said.day).is_some(), "not a day");
    Ok(said)
}

/// That somebody refused to be counted, or came back, to `relay`: nothing else is in it.
fn send_refusal(relay: &str, refused: bool) -> Result<()> {
    #[derive(Serialize)]
    struct Said {
        refused: bool,
    }
    #[derive(Deserialize)]
    struct Heard {
        counted: bool,
    }
    let message = client(relay)?
        .post(relay)
        .header("Content-Type", "application/json")
        .header("User-Agent", NO_VERSION)
        .body(serde_json::to_vec(&Said { refused })?);
    let Heard { counted } = serde_json::from_slice(&answer(message, MAX_ANSWER)?)?;
    ensure!(counted, "not counted");
    Ok(())
}

/// The relay of the tests, here and in `report.rs`.
#[cfg(test)]
pub(crate) mod fake {
    use std::{
        io::{Read, Write},
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    /// How long it waits to be let go, for a request, and for the rest of one.
    const LIMIT: Duration = Duration::from_secs(30);

    /// A relay on this PC that answers `answers` in turn at `path` and gives the requests it was sent.
    pub fn relay(path: &str, answers: &[&str]) -> (&'static str, thread::JoinHandle<Vec<String>>) {
        late(path, answers, mpsc::channel().1)
    }

    /// [`relay`], which takes nothing before `go` is dropped.
    pub fn late(path: &str, answers: &[&str], go: mpsc::Receiver<()>) -> (&'static str, thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}{path}", listener.local_addr().unwrap());
        let answers: Vec<String> = answers.iter().map(|&a| a.to_owned()).collect();
        let server = thread::spawn(move || {
            assert!(go.recv_timeout(LIMIT) != Err(mpsc::RecvTimeoutError::Timeout), "the fake relay was never let go");
            answers
                .into_iter()
                .map(|answer| {
                    listener.set_nonblocking(true).unwrap();
                    let until = Instant::now() + LIMIT;
                    let mut stream = loop {
                        match listener.accept() {
                            Ok((stream, _)) => break stream,
                            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until => {
                                thread::sleep(Duration::from_millis(10));
                            }
                            Err(e) => panic!("no request reached the fake relay: {e}"),
                        }
                    };
                    // (On Windows it is as the listener is.)
                    stream.set_nonblocking(false).unwrap();
                    stream.set_read_timeout(Some(LIMIT)).unwrap();
                    let mut asked = Vec::new();
                    let mut buffer = [0u8; 1024];
                    // The headers, then as many bytes as they say.
                    loop {
                        let n = stream.read(&mut buffer).expect("the fake relay got no whole request in time");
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
    /// Until the next message, in seconds.
    const AGAIN: u64 = EVERY * 60;

    fn relay(answers: &[&str]) -> (&'static str, thread::JoinHandle<Vec<String>>) {
        fake::relay("/v1/play", answers)
    }

    /// `tell`, waited for; whether a message left.
    fn told(base: &Path, relay: &str, now: u64) -> bool {
        tell(base, relay.to_owned(), "2.2.0", now).map(|sent| sent.join().unwrap()).is_some()
    }

    #[test]
    fn the_message_is_the_version_the_last_day_and_its_wait_and_nothing_else() {
        let base = tempfile::tempdir().unwrap();
        let (address, server) = relay(&[&ok(r#"{"day":"2026-12-22"}"#), &ok(r#"{"day":"2026-12-23"}"#)]);
        assert!(told(base.path(), address, NOW));
        assert!(told(base.path(), address, NOW + AGAIN));
        let asked = server.join().unwrap();
        for (text, body) in asked.iter().zip([r#"{"v":"2.2.0","for":60}"#, r#"{"v":"2.2.0","last":"2026-12-22","for":60}"#]) {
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
        assert_eq!(load(base.path()), Kept { day: Some("2026-12-23".into()), sent_at: NOW + AGAIN, refusal: None, stands: Some(EVERY), ..Kept::default() });
    }

    #[test]
    fn never_two_messages_within_the_hour_even_after_a_restart() {
        let base = tempfile::tempdir().unwrap();
        // Refused, and nobody there: a message that failed counts, it is not sent again.
        let (address, server) = relay(&["HTTP/1.1 429 Too Many\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"]);
        assert!(told(base.path(), address, NOW));
        assert_eq!(server.join().unwrap().len(), 1);
        for later in [0, 1, AGAIN - 1] {
            assert!(!told(base.path(), address, NOW + later), "{later} s later");
        }
        // Everything that lasts is in the file: this is what another launcher, or the next game, reads.
        assert_eq!(load(base.path()), Kept { day: None, sent_at: NOW, refusal: None, ..Kept::default() });
        assert!(told(base.path(), "http://127.0.0.1:9/v1/play", NOW + AGAIN), "tried, with no relay there");
        assert!(!told(base.path(), address, NOW + AGAIN + 5));
        // The clock put right by a few seconds, then set back by a day.
        assert!(!told(base.path(), address, NOW + AGAIN - 3));
        assert!(told(base.path(), "http://127.0.0.1:9/v1/play", NOW - 86_400));
    }

    /// The relay can ask for another wait, for the day it has too many of them or none to spare; not for one out of reason.
    #[test]
    fn the_relay_says_how_long_to_wait() {
        let base = tempfile::tempdir().unwrap();
        let said = |every: &str| ok(&format!(r#"{{"day":"2026-12-22","every":{every}}}"#));
        let (answers, mut at) = (["60", "10", "5", "25", "100000", "30"], NOW);
        let replies: Vec<String> = answers.iter().map(|every| said(every)).collect();
        let (address, server) = relay(&replies.iter().map(String::as_str).collect::<Vec<_>>());
        for wait in [60, 10, 60, 60, 60, 30] {
            assert!(told(base.path(), address, at));
            assert!(!told(base.path(), address, at + wait * 60 - 1), "{wait}");
            at += wait * 60;
        }
        let stood: Vec<String> = server.join().unwrap().iter().map(|sent| sent.rsplit_once("\"for\":").unwrap().1.to_owned()).collect();
        assert_eq!(stood, ["60}", "60}", "10}", "60}", "60}", "60}"]);
    }

    /// `tell_end`, waited for; whether a message left.
    fn end_told(base: &Path, relay: &str, now: u64) -> bool {
        tell_end(base, relay.to_owned(), now).map(|sent| sent.join().unwrap()).is_some()
    }

    #[test]
    fn the_end_of_a_game_is_told_once_and_the_next_one_a_minute_later() {
        let base = tempfile::tempdir().unwrap();
        let day = ok(r#"{"day":"2026-12-22","every":60}"#);
        let counted = ok(r#"{"counted":true}"#);
        let (address, server) = relay(&[&day, &counted, &day, &day]);
        // Nothing was said of a game: nothing of its end.
        assert!(!end_told(base.path(), address, NOW));
        assert!(told(base.path(), address, NOW));
        assert!(end_told(base.path(), address, NOW + 1_260));
        assert!(!end_told(base.path(), address, NOW + 1_261), "once");
        assert!(!told(base.path(), address, NOW + 1_260 + AFTER_ONE - 1));
        assert!(told(base.path(), address, NOW + 1_260 + AFTER_ONE));
        // The PC slept through the hour it stood for: the relay counts that game no more.
        let late = NOW + 1_260 + AFTER_ONE + AGAIN;
        assert!(!end_told(base.path(), address, late));
        assert!(told(base.path(), address, late));
        let asked = server.join().unwrap();
        assert!(asked[1].ends_with("\r\n\r\n{\"stop\":1260,\"for\":60}"), "{}", asked[1]);
        assert!(!asked[1].contains(updater::CURRENT_VERSION), "without the version: {}", asked[1]);
    }

    /// A message the relay did not take stands for nothing there, and a player who refused meanwhile is told of no more.
    #[test]
    fn the_end_of_a_game_nobody_counted_is_not_told() {
        let base = tempfile::tempdir().unwrap();
        assert!(told(base.path(), "http://127.0.0.1:9/v1/play", NOW));
        assert!(!end_told(base.path(), "http://127.0.0.1:9/v1/stop", NOW + 60));
        save(base.path(), &Kept { sent_at: NOW, stands: Some(60), ..Kept::default() }).unwrap();
        fs::write(base.path().join("launcher-config.json"), r#"{"countPlays":false}"#).unwrap();
        assert!(!end_told(base.path(), "http://127.0.0.1:9/v1/stop", NOW + 60));
    }

    const SOON: Duration = Duration::from_secs(10);

    fn body(server: thread::JoinHandle<Vec<String>>) -> String {
        server.join().unwrap()[0].split_once("\r\n\r\n").unwrap().1.to_owned()
    }

    #[test]
    fn a_game_that_dies_before_the_answer_has_its_end_told_once_it_is_in() {
        let base = tempfile::tempdir().unwrap();
        let (go, wait) = std::sync::mpsc::channel();
        let (play, counting) = fake::late("/v1/play", &[&ok(r#"{"day":"2026-12-22"}"#)], wait);
        let (stop, stopping) = fake::relay("/v1/stop", &[&ok(r#"{"counted":true}"#)]);
        let sent = tell(base.path(), play.to_owned(), "2.2.0", NOW).unwrap();
        let first = tell_end(base.path(), stop.to_owned(), NOW + 2).expect("the end waits for the answer");
        // Another game at once: it is not told of yet, and its end takes nothing of the first one's.
        assert!(tell(base.path(), play.to_owned(), "2.2.0", NOW + 3).is_none());
        let second = tell_end(base.path(), stop.to_owned(), NOW + 4);
        drop(go);
        sent.join().unwrap();
        first.join().unwrap();
        if let Some(second) = second {
            second.join().unwrap();
        }
        counting.join().unwrap();
        assert_eq!(body(stopping), r#"{"stop":2,"for":60}"#);
        assert_eq!(load(base.path()).stands, None);
        assert_eq!(load(base.path()).sent_at, NOW + 2 + AFTER_ONE - AGAIN);
    }

    #[test]
    fn a_launcher_that_closes_says_the_end_and_waits_for_it_to_leave() {
        let base = tempfile::tempdir().unwrap();
        let (play, counting) = relay(&[&ok(r#"{"day":"2026-12-22"}"#)]);
        assert!(told(base.path(), play, NOW));
        counting.join().unwrap();
        // The watching thread said the end and the relay has not taken it yet; or it has not got to it at all.
        for watched in [true, false] {
            save(base.path(), &Kept { sent_at: NOW, stands: Some(60), ..Kept::default() }).unwrap();
            let (done, answered) = std::sync::mpsc::channel::<()>();
            KEPT.lock().unwrap().insert(base.path().to_owned(), answered);
            drop(done);
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let (stop, stopping) = fake::late("/v1/stop", &[&ok(r#"{"counted":true}"#)], wait);
            if watched {
                assert!(tell_end(base.path(), stop.to_owned(), NOW + 5).is_some());
            }
            let released = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let flag = released.clone();
            let later = thread::spawn(move || {
                thread::sleep(Duration::from_millis(100));
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                drop(go);
            });
            close(base.path(), move || Some(stop.to_owned()), NOW + 5, SOON);
            assert!(released.load(std::sync::atomic::Ordering::SeqCst), "closed before the end left, {watched}");
            later.join().unwrap();
            assert_eq!(body(stopping), r#"{"stop":5,"for":60}"#);
        }
    }

    fn nobody() -> Option<String> {
        Some("http://127.0.0.1:9/v1/stop".to_owned())
    }

    /// Nor do the lock and what is done under it, the disk among it.
    #[test]
    fn a_lock_held_does_not_hold_the_launcher() {
        let base = tempfile::tempdir().unwrap();
        let held = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let start = Instant::now();
        close(base.path(), nobody, NOW, Duration::from_millis(100));
        assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
        drop(held);
    }

    #[test]
    fn a_relay_that_says_nothing_does_not_hold_the_launcher() {
        let base = tempfile::tempdir().unwrap();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (play, counting) = fake::late("/v1/play", &[&ok(r#"{"day":"2026-12-22"}"#)], wait);
        let sent = tell(base.path(), play.to_owned(), "2.2.0", NOW).unwrap();
        let start = Instant::now();
        close(base.path(), nobody, NOW + 1, Duration::from_millis(100));
        assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
        drop(go);
        sent.join().unwrap();
        counting.join().unwrap();
    }

    #[test]
    fn refused_while_the_answer_is_awaited_the_end_is_not_told() {
        let base = tempfile::tempdir().unwrap();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (play, counting) = fake::late("/v1/play", &[&ok(r#"{"day":"2026-12-22"}"#)], wait);
        let stop = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        stop.set_nonblocking(true).unwrap();
        let sent = tell(base.path(), play.to_owned(), "2.2.0", NOW).unwrap();
        let end = tell_end(base.path(), format!("http://{}/v1/stop", stop.local_addr().unwrap()), NOW + 1).unwrap();
        fs::write(base.path().join("launcher-config.json"), r#"{"countPlays":false}"#).unwrap();
        drop(go);
        sent.join().unwrap();
        end.join().unwrap();
        counting.join().unwrap();
        assert!(stop.accept().is_err(), "something was sent");
    }

    #[test]
    fn a_launcher_that_played_no_game_says_no_end_as_it_closes() {
        let base = tempfile::tempdir().unwrap();
        save(base.path(), &Kept { sent_at: NOW, stands: Some(60), ..Kept::default() }).unwrap();
        close(base.path(), nobody, NOW + 1, SOON);
        assert_eq!(load(base.path()).stands, Some(60));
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
            assert!(told(base.path(), address, NOW + i * AGAIN));
            assert_eq!(load(base.path()).day.as_deref(), Some("2026-12-22"), "answer {i}");
        }
        assert_eq!(server.join().unwrap().len(), answers.len());
        // A day written by hand that is not one is not sent.
        fs::write(path(base.path()), r#"{"day":"<script>","sentAt":3}"#).unwrap();
        assert_eq!(load(base.path()), Kept { day: None, sent_at: 3, refusal: None, ..Kept::default() });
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
        assert!(told(base.path(), nobody, NOW + AGAIN));
    }

    #[test]
    fn how_many_play_is_asked_every_half_hour_and_says_nothing_of_the_player() {
        let base = tempfile::tempdir().unwrap();
        let more = format!(r#"{{"playing":1284,"today":5120,"everyone":9000,"since":"2026-12-25","days":[{}["2026-12-25",5120]]}}"#, r#"["2026-12-24",4096],"#.repeat(60));
        let (address, server) = fake::relay("/v1/now", &[&ok(&more), &ok(r#"{"playing":0}"#)]);
        let (last, start) = (Asked::default(), Instant::now());
        let at = |seconds: u64| asked(&last, base.path(), address, start + Duration::from_secs(seconds));
        assert_eq!([at(0), at(1), at(1_799)], [Some(1284); 3]);
        assert_eq!([at(1_800), at(3_599)], [Some(0); 2]);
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

    const NOBODY: &str = "http://127.0.0.1:9/v1/refused";
    const COUNTED: &str = r#"{"counted":true}"#;

    /// The window saves the switch as `on`, as `main.rs` does it; then what is due is told to `relay`, and waited for.
    fn turn(base: &Path, on: bool, relay: &str) {
        let before = wanted(base);
        fs::write(base.join("launcher-config.json"), format!(r#"{{"countPlays":{on}}}"#)).unwrap();
        note(base, before, on);
        start(base, relay);
    }

    /// The launcher starts with `relay` there.
    fn start(base: &Path, relay: &str) {
        if let Some(sent) = tell_refusal(base, relay.to_owned()) {
            sent.join().unwrap();
        }
    }

    /// The bodies of the requests a relay was sent.
    fn bodies(server: thread::JoinHandle<Vec<String>>) -> Vec<String> {
        server.join().unwrap().iter().map(|text| text.split_once("\r\n\r\n").unwrap().1.to_owned()).collect()
    }

    #[test]
    fn a_refusal_is_told_once_and_says_nothing_but_that() {
        let base = tempfile::tempdir().unwrap();
        // A player counted until now: neither the day nor the time of it goes along.
        save(base.path(), &Kept { day: Some("2026-12-25".into()), sent_at: NOW, refusal: None, ..Kept::default() }).unwrap();
        let (address, server) = fake::relay("/v1/refused", &[&ok(COUNTED)]);
        turn(base.path(), false, address);
        let asked = server.join().unwrap();
        let (head, sent) = asked[0].split_once("\r\n\r\n").unwrap();
        assert_eq!(sent, r#"{"refused":true}"#);
        let mut lines: Vec<String> = head.lines().map(str::to_ascii_lowercase).collect();
        assert_eq!(lines.remove(0), "post /v1/refused http/1.1");
        lines.sort();
        let host = address.trim_start_matches("http://").trim_end_matches("/v1/refused");
        assert_eq!(
            lines,
            [
                "accept: */*".to_owned(),
                "content-length: 16".to_owned(),
                "content-type: application/json".to_owned(),
                format!("host: {host}"),
                "user-agent: mandy-launcher".to_owned(),
            ]
        );
        assert_eq!(load(base.path()), Kept { day: Some("2026-12-25".into()), sent_at: NOW, refusal: Some(Refusal::Told), ..Kept::default() });
        // Then nothing any more: not at the next starts, nor with another setting saved, nor for a game.
        for _ in 0..3 {
            assert!(tell_refusal(base.path(), NOBODY.to_owned()).is_none());
        }
        note(base.path(), false, false);
        assert!(tell_refusal(base.path(), NOBODY.to_owned()).is_none());
        assert!(!told(base.path(), "http://127.0.0.1:9/v1/play", NOW + AGAIN));
    }

    #[test]
    fn who_comes_back_is_told_of_once_and_the_switch_is_not_followed_further() {
        let base = tempfile::tempdir().unwrap();
        let (address, server) = fake::relay("/v1/refused", &[&ok(COUNTED), &ok(COUNTED)]);
        turn(base.path(), false, address);
        turn(base.path(), true, address);
        assert_eq!(load(base.path()).refusal, Some(Refusal::Back));
        for on in [false, true, false] {
            turn(base.path(), on, NOBODY);
            assert!(due(base.path()).is_none());
        }
        assert_eq!(bodies(server), [r#"{"refused":true}"#, r#"{"refused":false}"#]);
    }

    #[test]
    fn a_refusal_that_did_not_get_through_goes_at_the_next_start_until_it_is_told() {
        let base = tempfile::tempdir().unwrap();
        turn(base.path(), false, NOBODY);
        // The relay before this path existed, one that is full, a hotspot's page, and answers that are not one.
        let answers = [
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
            "HTTP/1.1 429 Too Many\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
            ok("<html>"),
            ok(""),
            ok(r#"{"counted":false}"#),
            ok(r#"{"day":"2026-12-26"}"#),
            ok(&format!(r#"{{"counted":true,"more":"{}"}}"#, "x".repeat(400))),
            ok(COUNTED),
        ];
        let (address, server) = fake::relay("/v1/refused", &answers.iter().map(String::as_str).collect::<Vec<_>>());
        for n in 0..answers.len() {
            assert_eq!(load(base.path()).refusal, Some(Refusal::Due), "before answer {n}");
            start(base.path(), address);
        }
        assert_eq!(load(base.path()).refusal, Some(Refusal::Told));
        start(base.path(), address);
        assert_eq!(bodies(server), vec![r#"{"refused":true}"#; answers.len()]);
    }

    #[test]
    fn what_changed_before_it_was_told_is_not_told() {
        let base = tempfile::tempdir().unwrap();
        // Refused and taken back with nobody there: nothing happened.
        turn(base.path(), false, NOBODY);
        turn(base.path(), true, NOBODY);
        assert_eq!(load(base.path()).refusal, None);
        // Told, then back and refused again with nobody there: the refusal the relay knows stands.
        let (address, server) = fake::relay("/v1/refused", &[&ok(COUNTED)]);
        turn(base.path(), false, address);
        turn(base.path(), true, NOBODY);
        assert_eq!(load(base.path()).refusal, Some(Refusal::BackDue));
        turn(base.path(), false, NOBODY);
        assert_eq!(load(base.path()).refusal, Some(Refusal::Told));
        assert_eq!(bodies(server).len(), 1);
        // Turned the other way by an older launcher, which notes nothing: only what is still so is told.
        for (kept, on) in [(Refusal::Due, true), (Refusal::BackDue, false)] {
            save(base.path(), &Kept { refusal: Some(kept), ..Kept::default() }).unwrap();
            fs::write(base.path().join("launcher-config.json"), format!(r#"{{"countPlays":{on}}}"#)).unwrap();
            assert!(tell_refusal(base.path(), NOBODY.to_owned()).is_none(), "{kept:?}");
        }
    }

    #[test]
    fn turned_on_again_while_the_refusal_is_on_its_way_both_are_told() {
        let base = tempfile::tempdir().unwrap();
        turn(base.path(), false, NOBODY);
        // The relay has it, and before that is noted the player is back.
        note(base.path(), false, true);
        noted(base.path(), true).unwrap();
        assert_eq!(load(base.path()).refusal, Some(Refusal::BackDue));
        fs::write(base.path().join("launcher-config.json"), r#"{"countPlays":true}"#).unwrap();
        let (address, server) = fake::relay("/v1/refused", &[&ok(COUNTED)]);
        start(base.path(), address);
        assert_eq!(bodies(server), [r#"{"refused":false}"#]);
        // Refused again while that one is on its way: both are told, and that is the end of it.
        save(base.path(), &Kept { refusal: Some(Refusal::BackDue), ..Kept::default() }).unwrap();
        note(base.path(), true, false);
        noted(base.path(), false).unwrap();
        assert_eq!(load(base.path()).refusal, Some(Refusal::Back));
    }

    #[test]
    fn who_refused_before_this_was_said_is_left_alone() {
        let base = tempfile::tempdir().unwrap();
        let config = base.path().join("launcher-config.json");
        fs::write(&config, r#"{"countPlays":false,"countSaid":true}"#).unwrap();
        // The next starts, another setting saved, and the day of a last game: nothing is sent, nothing is marked.
        fs::write(path(base.path()), r#"{"day":"2026-12-24","sentAt":5}"#).unwrap();
        for _ in 0..2 {
            assert!(tell_refusal(base.path(), NOBODY.to_owned()).is_none());
            note(base.path(), wanted(base.path()), false);
        }
        assert_eq!(fs::read_to_string(path(base.path())).unwrap(), r#"{"day":"2026-12-24","sentAt":5}"#);
        // Counted again: nobody was told that they refused, so nobody is told that they are back.
        turn(base.path(), true, NOBODY);
        assert_eq!(load(base.path()).refusal, None);
        // Off once more, now that it is said.
        turn(base.path(), false, NOBODY);
        assert_eq!(load(base.path()).refusal, Some(Refusal::Due));
    }

    #[test]
    fn a_game_keeps_what_the_relay_knows_of_a_refusal() {
        let base = tempfile::tempdir().unwrap();
        save(base.path(), &Kept { refusal: Some(Refusal::Back), ..Kept::default() }).unwrap();
        let (address, server) = relay(&[&ok(r#"{"day":"2026-12-26"}"#)]);
        assert!(told(base.path(), address, NOW));
        server.join().unwrap();
        assert_eq!(load(base.path()), Kept { day: Some("2026-12-26".into()), sent_at: NOW, refusal: Some(Refusal::Back), stands: Some(EVERY), ..Kept::default() });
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
        chosen(dir.path(), true, false);
        catch_up(dir.path());
        assert!(!path(dir.path()).exists());
        #[cfg(not(feature = "real-places"))]
        assert_eq!(address_book::relay(REFUSED).as_deref(), Some("https://relay.example/v1/refused"));
        #[cfg(not(feature = "real-places"))]
        assert_eq!(address_book::relay(PLAYING_NOW).as_deref(), Some("https://relay.example/v1/now"));
    }

    #[test]
    fn no_test_can_reach_the_teams_relay() {
        const RELAY: &str = "https://relay.example/v1/play";
        let error = send(RELAY, "2.2.0", None, EVERY).unwrap_err();
        assert!(error.to_string().starts_with("a test reached for"), "{error}");
        assert!(send_refusal("https://relay.example/v1/refused", true).unwrap_err().to_string().starts_with("a test reached for"));
        assert!(ask("https://relay.example/v1/now").unwrap_err().to_string().starts_with("a test reached for"));
        // Nor through the thread a game starts.
        let base = tempfile::tempdir().unwrap();
        assert!(told(base.path(), RELAY, NOW));
        assert_eq!(load(base.path()), Kept { day: None, sent_at: NOW, refusal: None, ..Kept::default() }, "nothing answered");
    }
}
