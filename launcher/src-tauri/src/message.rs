//! The team's message to every player, without an update of the launcher: a small JSON file on Mandy's forge, or at the next
//! place of the address book (`address_book.rs`) when the forge does not give it, read when the launcher opens and rarely
//! after that.
//! docs/launcher-message.md says how to write one.
//!
//! The file can show a text and one button, and nothing else: plain text in bounded sizes, a link to Mandy's Discord
//! or to one of its pages only ([`may_open`], checked here and again when it is opened), no address, command or setting.
//! A file with anything unexpected in it is ignored whole ([`read`]). The request says nothing of the player: a GET with
//! the updater's User-Agent. Nothing waits for it, and a failure is not shown.

use std::{cell::Cell, collections::BTreeMap, io::Read, path::Path, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};

use crate::{
    address_book::{self, Known},
    config::LANGUAGES,
    scramble, settings, updater,
};

/// Its name at every place that has no other for it (`place.rs`): on the forge and GitHub, in a branch of its own (`news`),
/// so that a message is not a commit of the code.
const FILE: &str = "launcher-message.json";

const MAX_FILE: u64 = 16 * 1024;
/// The same scrambled (`scramble.rs`): twice as long, with its line breaks.
const MAX_SENT: u64 = 2 * MAX_FILE + MAX_FILE / 8;
const MAX_ID: usize = 64;
const MAX_TITLE: usize = 80;
const MAX_TEXT: usize = 700;
const MAX_BUTTON: usize = 32;
const MAX_LINK: usize = 200;
const TIMEOUT: Duration = Duration::from_secs(8);
const MAX_REDIRECTS: usize = 2;

/// A text by language; the window takes the player's, else English, which is always there.
type Texts = BTreeMap<String, String>;

/// The file as it is written. An unknown field is an error: a misspelt `end` must not make a message that stays.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct File {
    id: String,
    title: Texts,
    text: Texts,
    #[serde(default)]
    button: Option<Button>,
    #[serde(default)]
    start: Option<String>,
    #[serde(default)]
    end: Option<String>,
    #[serde(default)]
    min_version: Option<String>,
    #[serde(default)]
    max_version: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Button {
    label: Texts,
    url: String,
}

/// A message to show: what the window gets.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Message {
    /// Shown once per id (config.rs `messages_seen`).
    id: String,
    title: Texts,
    text: Texts,
    button: Option<Button>,
    /// Its first day, in seconds since 1970, when the file says one.
    date: Option<i64>,
}

/// Whether the launcher opens `url` from a message: an invite of Discord, or a page of Mandy ([`Known::is_page`]), written
/// plainly (no port, user, query, fragment, percent sign or dot segment), on a host that is still its own.
pub(crate) fn may_open(url: &str, book: &Known) -> bool {
    if url.len() > MAX_LINK {
        return false;
    }
    if let Some(code) = url.strip_prefix("https://discord.gg/") {
        return (2..=32).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    }
    book.is_page(url)
}

/// A character that has no place in a plain text: controls (a line break only where `breaks`), and the marks that turn
/// the direction of the text around, with which one address can be made to look like another.
fn unwanted(c: char, breaks: bool) -> bool {
    (c.is_control() && !(breaks && c == '\n'))
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

fn check_texts(what: &str, texts: &Texts, most: usize, breaks: bool) -> Result<()> {
    ensure!(texts.contains_key("en"), "{what} has no English text");
    for (language, text) in texts {
        ensure!(LANGUAGES.contains(&language.as_str()), "{what} has an unknown language, {language}");
        ensure!(!text.trim().is_empty(), "{what} is empty in {language}");
        ensure!(text.chars().count() <= most, "{what} is over {most} characters in {language}");
        ensure!(!text.chars().any(|c| unwanted(c, breaks)), "{what} has a character that is not plain text in {language}");
    }
    Ok(())
}

/// Days since 1970-01-01 of a date of the Gregorian calendar (Howard Hinnant's `days_from_civil`).
pub(crate) fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// `2026-12-22`, a real day: its three numbers.
pub(crate) fn parse_day(text: &str) -> Option<(i64, i64, i64)> {
    let digits = |s: &str, n: usize| (s.len() == n && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<i64>().ok())?;
    let mut parts = text.split('-');
    let (year, month, day) = (digits(parts.next()?, 4)?, digits(parts.next()?, 2)?, digits(parts.next()?, 2)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let most = match month {
        4 | 6 | 9 | 11 => 30,
        2 => 28 + i64::from(leap),
        1..=12 => 31,
        _ => return None,
    };
    (parts.next().is_none() && year >= 2020 && (1..=most).contains(&day)).then_some((year, month, day))
}

/// A `start` or an `end`: `2026-12-22` (a whole day: an end is its last second) or `2026-12-22T18:30Z`, both UTC.
fn parse_time(text: &str, end: bool) -> Result<i64> {
    let (date, clock) = text.split_once('T').map_or((text, None), |(date, clock)| (date, Some(clock)));
    let (year, month, day) = parse_day(date).with_context(|| format!("{text} is not a date"))?;
    let seconds = match clock {
        None if end => 86_399,
        None => 0,
        Some(clock) => {
            let two = |s: &str| (s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<i64>().ok())?;
            clock
                .strip_suffix('Z')
                .and_then(|clock| clock.split_once(':'))
                .and_then(|(hour, minute)| Some((two(hour)?, two(minute)?)))
                .filter(|(hour, minute)| *hour < 24 && *minute < 60)
                .map(|(hour, minute)| hour * 3600 + minute * 60)
                .with_context(|| format!("{text} is not a time (2026-12-22T18:30Z)"))?
        }
    };
    Ok(days(year, month, day) * 86_400 + seconds)
}

/// The file's message, checked whole, with when and to which versions it is shown.
fn checked(bytes: &[u8], book: &Known) -> Result<(File, Option<i64>, Option<i64>)> {
    let bytes = &*scramble::plain(bytes);
    ensure!(bytes.len() as u64 <= MAX_FILE, "the file is over {MAX_FILE} bytes");
    let file: File = serde_json::from_slice(settings::without_bom(bytes))?;
    ensure!(
        !file.id.is_empty()
            && file.id.len() <= MAX_ID
            && file.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "the id is not made of a-z, 0-9 and -"
    );
    check_texts("title", &file.title, MAX_TITLE, false)?;
    check_texts("text", &file.text, MAX_TEXT, true)?;
    if let Some(button) = &file.button {
        check_texts("button", &button.label, MAX_BUTTON, false)?;
        ensure!(may_open(&button.url, book), "the button's address is not one a message may open");
    }
    let start = file.start.as_deref().map(|text| parse_time(text, false)).transpose()?;
    let end = file.end.as_deref().map(|text| parse_time(text, true)).transpose()?;
    ensure!(start.zip(end).is_none_or(|(start, end)| start <= end), "it ends before it starts");
    for version in [&file.min_version, &file.max_version].into_iter().flatten() {
        ensure!(updater::is_version(version), "{version} is not a version");
    }
    Ok((file, start, end))
}

/// The message in `bytes` for `version` at `now` (seconds since 1970); `None` when it is not for now or not for this
/// version, an error when anything in the file is not as it should be.
fn read(bytes: &[u8], now: i64, version: &str, book: &Known) -> Result<Option<Message>> {
    let (file, start, end) = checked(bytes, book)?;
    let too_old = file.min_version.as_deref().is_some_and(|min| updater::is_newer(version, min));
    let too_new = file.max_version.as_deref().is_some_and(|max| updater::is_newer(max, version));
    if start.is_some_and(|start| now < start) || end.is_some_and(|end| now > end) || too_old || too_new {
        return Ok(None);
    }
    Ok(Some(Message { id: file.id, title: file.title, text: file.text, button: file.button, date: start }))
}

/// A redirect is followed on the same host only, over the same scheme, and at most [`MAX_REDIRECTS`] times.
fn same_host() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let start = attempt.previous().first();
        let same = start.is_some_and(|start| {
            let to = attempt.url();
            to.scheme() == start.scheme() && to.host_str() == start.host_str() && to.port() == start.port()
        });
        if same && attempt.previous().len() <= MAX_REDIRECTS { attempt.follow() } else { attempt.stop() }
    })
}

/// The file at `url`; `None` when there is none (HTTP 404).
pub(crate) fn fetch(url: &str, timeout: Duration) -> Result<Option<Vec<u8>>> {
    let answer = Client::builder()
        .connect_timeout(timeout)
        .timeout(timeout)
        .redirect(same_host())
        .user_agent(updater::user_agent())
        .build()?
        .get(url)
        .send()?;
    match answer.status().as_u16() {
        200 => {}
        404 => return Ok(None),
        status => bail!("HTTP {status}"),
    }
    let mut bytes = Vec::new();
    answer.take(MAX_SENT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_SENT, "the file is over {MAX_SENT} bytes");
    Ok(Some(bytes))
}

/// The file at the first of `addresses` that gives one; `None` when none does and one at least says that it has none.
/// One that `good` refuses is as a file that is not there.
fn fetch_first(addresses: &[String], timeout: Duration, good: &dyn Fn(&[u8]) -> bool) -> Result<Option<Vec<u8>>> {
    let mut failures = Vec::new();
    for address in addresses {
        match fetch(address, timeout) {
            Ok(Some(bytes)) if good(&bytes) => return Ok(Some(bytes)),
            Ok(_) => {}
            Err(error) if address_book::is_public(address) => failures.push(format!("{error:#}")),
            // An error can name the address, which is not for a log.
            Err(_) => failures.push("another place does not give it".to_owned()),
        }
    }
    ensure!(failures.len() < addresses.len(), "{}", failures.join("; "));
    Ok(None)
}

/// The message to show now, if there is one.
pub fn current(base: &Path) -> Result<Option<Message>> {
    let addresses = address_book::addresses(base, FILE);
    // Built without a list of places: nobody to ask.
    if addresses.is_empty() {
        return Ok(None);
    }
    let refused = Cell::new(false);
    let ask = |book: &Known| {
        refused.set(false);
        fetch_first(&addresses, TIMEOUT, &|bytes| {
            let good = book.vouches_for(&scramble::plain(bytes));
            refused.set(refused.get() || !good);
            good
        })
    };
    let mut book = address_book::last(base);
    let mut found = ask(&book)?;
    // A message the last book does not know: a later one may (a launcher that has a key shows no other).
    if found.is_none() && refused.get() {
        book = address_book::current(base, &|line| updater::log_line(base, line));
        found = ask(&book)?;
    }
    let Some(bytes) = found else { return Ok(None) };
    read(&bytes, crate::stats::now() as i64, updater::CURRENT_VERSION, &book)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_797_940_800; // 2026-12-22 12:00 UTC

    fn read_at(file: &serde_json::Value, now: i64, version: &str) -> Result<Option<Message>> {
        read(file.to_string().as_bytes(), now, version, &Known::default())
    }

    fn full() -> serde_json::Value {
        json!({
            "id": "discord-2026-12",
            "title": { "en": "Our Discord has moved", "fr": "Le Discord a changé d’adresse" },
            "text": { "en": "Join the new one.\nBeware of private links." },
            "button": { "label": { "en": "Join" }, "url": "https://discord.gg/GrandTheftPC" },
            "start": "2026-12-22",
            "end": "2026-12-29",
            "minVersion": "2.2.0",
            "maxVersion": "2.2.9"
        })
    }

    /// `full` with `change` made to it.
    fn with(change: impl FnOnce(&mut serde_json::Value)) -> serde_json::Value {
        let mut file = full();
        change(&mut file);
        file
    }

    #[test]
    fn a_message_is_shown_between_its_dates_and_to_its_versions() {
        let message = read_at(&full(), NOW, "2.2.0").unwrap().unwrap();
        assert_eq!(message.id, "discord-2026-12");
        assert_eq!(message.title["fr"], "Le Discord a changé d’adresse");
        assert_eq!(message.button.unwrap().url, "https://discord.gg/GrandTheftPC");
        assert_eq!(message.date, Some(NOW - 12 * 3600));

        let day = 86_400;
        let start = NOW - 12 * 3600;
        assert!(read_at(&full(), start - 1, "2.2.0").unwrap().is_none(), "not before its first day");
        assert!(read_at(&full(), start, "2.2.0").unwrap().is_some());
        assert!(read_at(&full(), start + 8 * day - 1, "2.2.0").unwrap().is_some(), "its last day is whole");
        assert!(read_at(&full(), start + 8 * day, "2.2.0").unwrap().is_none());
        for (version, shown) in [("2.1.4", false), ("2.2.0", true), ("2.2.9", true), ("2.3.0", false)] {
            assert_eq!(read_at(&full(), NOW, version).unwrap().is_some(), shown, "{version}");
        }
    }

    #[test]
    fn only_the_id_and_the_english_texts_are_needed() {
        let file = json!({ "id": "a", "title": { "en": "Hi" }, "text": { "en": "There" } });
        let message = read_at(&file, NOW, "2.2.0").unwrap().unwrap();
        assert_eq!((message.button, message.date), (None, None));
        // Saved by an editor that writes a mark at the start of the file.
        let marked = [b"\xEF\xBB\xBF".as_slice(), file.to_string().as_bytes()].concat();
        assert!(read(&marked, NOW, "2.2.0", &Known::default()).unwrap().is_some());
        // Scrambled for a place where a search must not find it.
        let hidden = scramble::tests::scrambled(&marked, [7; 8]);
        assert_eq!(read(&hidden, NOW, "2.2.0", &Known::default()).unwrap().unwrap().id, "a");
    }

    #[test]
    fn anything_unexpected_ignores_the_whole_file() {
        let long = |n: usize| "é".repeat(n);
        let cases: Vec<(&str, serde_json::Value)> = vec![
            ("a list", json!([full()])),
            ("an unknown field", with(|f| f["run"] = json!("calc.exe"))),
            ("a misspelt field", with(|f| f["ends"] = json!("2026-12-23"))),
            ("no id", with(|f| drop(f.as_object_mut().unwrap().remove("id")))),
            ("an id with a space", with(|f| f["id"] = json!("a b"))),
            ("an id too long", with(|f| f["id"] = json!("a".repeat(MAX_ID + 1)))),
            ("no English title", with(|f| f["title"] = json!({ "fr": "Salut" }))),
            ("an empty title", with(|f| f["title"] = json!({ "en": "  " }))),
            ("a title too long", with(|f| f["title"]["en"] = json!(long(MAX_TITLE + 1)))),
            ("a title on two lines", with(|f| f["title"]["en"] = json!("a\nb"))),
            ("a text too long", with(|f| f["text"]["en"] = json!(long(MAX_TEXT + 1)))),
            ("a language the launcher does not have", with(|f| f["text"]["xx"] = json!("?"))),
            ("a text that is a number", with(|f| f["text"]["en"] = json!(3))),
            ("a control character", with(|f| f["text"]["en"] = json!("a\u{1b}[31m"))),
            ("a text turned around", with(|f| f["button"]["label"]["en"] = json!("a\u{202e}b"))),
            ("a button with more", with(|f| f["button"]["command"] = json!("x"))),
            ("a button without an address", with(|f| f["button"] = json!({ "label": { "en": "Go" } }))),
            ("a button elsewhere", with(|f| f["button"]["url"] = json!("https://example.com/"))),
            ("a day that is not one", with(|f| f["start"] = json!("2026-02-30"))),
            ("a date written another way", with(|f| f["end"] = json!("29/12/2026"))),
            ("an end before the start", with(|f| f["end"] = json!("2026-12-21"))),
            ("a version that is not one", with(|f| f["minVersion"] = json!("latest"))),
        ];
        for (what, file) in cases {
            assert!(read_at(&file, NOW, "2.2.0").is_err(), "{what}: {file}");
        }
        for bytes in [b"".as_slice(), b"{}", b"<html>", b"null", b"\xff\xfe{", &[b' '; 20_000]] {
            assert!(read(bytes, NOW, "2.2.0", &Known::default()).is_err());
        }
        // The longest texts there may be.
        assert!(read_at(&with(|f| f["text"]["en"] = json!(long(MAX_TEXT))), NOW, "2.2.0").unwrap().is_some());
    }

    #[test]
    fn a_time_is_a_day_or_a_day_and_an_hour_in_utc() {
        assert_eq!(parse_time("1970-01-01", false).ok(), None, "no year before 2020");
        assert_eq!(parse_time("2026-12-22", false).unwrap(), NOW - 12 * 3600);
        assert_eq!(parse_time("2026-12-22", true).unwrap(), NOW + 12 * 3600 - 1);
        assert_eq!(parse_time("2026-12-22T12:00Z", false).unwrap(), NOW);
        assert_eq!(parse_time("2028-02-29", false).unwrap(), 1_835_395_200);
        for wrong in ["2026-12-22T12:00", "2026-12-22T24:00Z", "2026-12-22T1:00Z", "2026-13-01", "2027-02-29", "2026-1-2", "", "2026-12-22-1"] {
            assert!(parse_time(wrong, false).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_message_opens_mandys_discord_site_forge_and_github_only() {
        for url in [
            "https://discord.gg/GrandTheftPC",
            "https://forge.example",
            "https://forge.example/",
            "https://forge.example/download",
            "https://git.forge.example/Mandy/Mandy",
            "https://git.forge.example/Mandy/Mandy/releases/tag/v2.2.0",
            "https://github.com/sample-team/mandy",
            "https://github.com/sample-team/mandy/releases/tag/v2.2.0",
            "https://github.com/sample-team/mandy/issues/12",
        ] {
            assert!(may_open(url, &Known::default()), "{url}");
        }
        for url in [
            "http://discord.gg/GrandTheftPC",
            "https://discord.gg/",
            "https://discord.gg/a/b",
            "https://discord.gg/abc?x=1",
            "https://discord.gg.evil.example/abc",
            "https://discord.com/invite/abc",
            "https://github.com/sample-team",
            "https://github.com/sample-team/",
            "https://github.com/Sample-Team/mandy",
            "https://github.com/sample-team2/mandy",
            "https://github.com/sample-team/../evil/x",
            "https://github.com/sample-team/%2e%2e/evil",
            "https://github.com/sample-team/mandy#x",
            "https://github.com/sample-team/mandy releases",
            "https://github.com@evil.example/sample-team/mandy",
            "https://github.com:444/sample-team/mandy",
            "http://forge.example/",
            "https://forge.example.evil.example/",
            "https://forge.examplex/",
            "https://forge.example@evil.example/",
            "https://forge.example:444/",
            "https://forge.example//evil.example",
            "https://forge.example/../x",
            "https://forge.example/%2e%2e/x",
            "https://forge.example/a?to=evil.example",
            "https://forge.example/a#x",
            "https://www.forge.example/",
            "http://git.forge.example/Mandy/Mandy",
            "https://git.forge.example",
            "https://git.forge.example/Mandy",
            "https://git.forge.example/Mandy/",
            "https://git.forge.example/mandy/mandy",
            "https://git.forge.example/Mandy2/Mandy",
            "https://git.forge.example/someone/Mandy",
            "https://git.forge.example/Mandy/../someone/x",
            "https://git.forge.example/Mandy/%2e%2e/someone",
            "https://git.forge.example/Mandy/Mandy?x=1",
            "https://git.forge.example/Mandy/Mandy#x",
            "https://git.forge.example@evil.example/Mandy/Mandy",
            "https://git.forge.example:444/Mandy/Mandy",
            "https://git.forge.example.evil.example/Mandy/Mandy",
            "file:///C:/Windows/System32/calc.exe",
            "calc.exe",
            "",
        ] {
            assert!(!may_open(url, &Known::default()), "{url}");
        }
        for start in ["https://github.com/sample-team/", "https://git.forge.example/Mandy/", "https://forge.example/"] {
            assert!(!may_open(&format!("{start}{}", "a".repeat(MAX_LINK)), &Known::default()));
        }
    }

    /// Answers each request in turn with one of `answers`, and gives the requests it was sent.
    fn serve(answers: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            answers
                .into_iter()
                .map(|answer| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut asked = [0u8; 4096];
                    let n = stream.read(&mut asked).unwrap();
                    let _ = stream.write_all(answer.as_bytes());
                    String::from_utf8_lossy(&asked[..n]).into_owned()
                })
                .collect()
        });
        (address, server)
    }

    fn answer(status: &str, more: &str, body: &str) -> String {
        format!("HTTP/1.1 {status}\r\n{more}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    #[test]
    fn the_request_says_nothing_of_the_player() {
        let body = full().to_string();
        let (address, server) = serve(vec![answer("200 OK", "", &body)]);
        let bytes = fetch(&format!("{address}/launcher-message.json"), TIMEOUT).unwrap().unwrap();
        assert_eq!(bytes, body.as_bytes());
        let asked = server.join().unwrap().remove(0);
        let mut lines: Vec<String> = asked.lines().filter(|l| !l.is_empty()).map(str::to_ascii_lowercase).collect();
        assert_eq!(lines.remove(0), "get /launcher-message.json http/1.1");
        lines.sort();
        let host = address.trim_start_matches("http://");
        assert_eq!(
            lines,
            ["accept: */*".to_owned(), format!("host: {host}"), format!("user-agent: {}", updater::user_agent().to_ascii_lowercase())]
        );
    }

    #[test]
    fn a_missing_a_large_or_a_moved_file_gives_no_message() {
        let get = |answers: Vec<String>| {
            let (address, server) = serve(answers);
            let got = fetch(&address, TIMEOUT);
            server.join().unwrap();
            got
        };
        assert!(get(vec![answer("404 Not Found", "", "no")]).unwrap().is_none());
        assert!(get(vec![answer("500 Oops", "", "no")]).is_err());
        assert!(get(vec![answer("200 OK", "", &"x".repeat(MAX_SENT as usize + 1))]).is_err());
        // To another host: not followed, and the redirect itself is no file.
        let away = answer("302 Found", "Location: https://evil.example/launcher-message.json\r\n", "");
        assert!(get(vec![away]).is_err());
        // Nobody there.
        assert!(fetch("http://127.0.0.1:9/", Duration::from_millis(400)).is_err());
    }

    /// A page of Mandy on a host that is no longer its own is not opened, though the program knows it.
    #[test]
    fn a_link_to_a_host_that_is_gone_is_not_opened() {
        let gone = |host: &str| address_book::tests::known_without(&[host], "2.3.0", "", &["https://new.example/a.zip"], true);
        for url in ["https://forge.example", "https://forge.example/news", "https://git.forge.example/Mandy/Mandy"] {
            assert!(may_open(url, &Known::default()) && may_open(url, &gone("github.com")) && !may_open(url, &gone("forge.example")), "{url}");
        }
        assert!(!may_open("https://github.com/sample-team/mandy", &gone("github.com")));
        assert!(may_open("https://discord.gg/sample", &gone("forge.example")) && !may_open("https://evil.example/", &Known::default()));
    }

    /// The forge first; GitHub only when the forge does not give the file (it has none, answers badly, or is not there).
    #[test]
    fn the_forges_message_comes_first_then_githubs() {
        let addresses = address_book::addresses(Path::new("no such folder"), FILE);
        assert!(addresses[0].starts_with("https://git.forge.example/Mandy/Mandy/raw/branch/news/"));
        assert!(addresses[1].starts_with("https://raw.githubusercontent.com/sample-team/mandy/news/"));
        let ok = |body: &str| Some(answer("200 OK", "", body));
        let missing = || Some(answer("404 Not Found", "", "no"));
        let broken = || Some(answer("503 Service Unavailable", "", "no"));
        // What the forge and GitHub answer (`None`: nobody there), what comes of it, and whether GitHub is asked.
        type Case = (Option<String>, Option<String>, Result<Option<&'static str>, ()>, bool);
        let cases: Vec<Case> = vec![
            (ok("forge"), ok("github"), Ok(Some("forge")), false),
            (missing(), ok("github"), Ok(Some("github")), true),
            (broken(), ok("github"), Ok(Some("github")), true),
            (None, ok("github"), Ok(Some("github")), true),
            (missing(), missing(), Ok(None), true),
            (missing(), broken(), Ok(None), true),
            (broken(), missing(), Ok(None), true),
            (broken(), broken(), Err(()), true),
            (None, None, Err(()), true),
        ];
        for (at, (forge, github, expected, asks_github)) in cases.into_iter().enumerate() {
            let place = |answer: &Option<String>| match answer {
                Some(answer) => serve(vec![answer.clone()]),
                None => ("http://127.0.0.1:9".to_owned(), std::thread::spawn(Vec::new)),
            };
            let ((forge_at, forge_server), (github_at, github_server)) = (place(&forge), place(&github));
            let got = fetch_first(&[forge_at.clone(), github_at.clone()], Duration::from_millis(800), &|_| true);
            assert_eq!(got.map_err(drop), expected.map(|body| body.map(|b| b.as_bytes().to_vec())), "case {at}");
            forge_server.join().unwrap();
            if asks_github {
                github_server.join().unwrap();
            } else {
                assert!(!github_server.is_finished(), "case {at}: GitHub was asked");
            }
        }
    }

    #[test]
    fn a_redirect_on_the_same_host_is_followed() {
        let (address, server) = serve(vec![answer("302 Found", "Location: /b\r\n", ""), answer("200 OK", "", "here")]);
        assert_eq!(fetch(&format!("{address}/a"), TIMEOUT).unwrap().unwrap(), b"here");
        assert!(server.join().unwrap()[1].starts_with("GET /b "));
    }

    #[test]
    fn the_example_in_the_docs_is_a_message() {
        let example = include_bytes!("../../../docs/launcher-message.example.json");
        let (file, ..) = checked(example, &Known::default()).unwrap();
        assert_eq!(file.title.len(), LANGUAGES.len(), "the example shows every language");
        assert_eq!(file.text.len(), LANGUAGES.len());
    }

    /// Before a message is published (docs/launcher-message.md):
    /// `$env:MANDY_MESSAGE='<file>'; cargo test --offline message_file -- --ignored --nocapture`
    #[test]
    #[ignore = "reads the file named by MANDY_MESSAGE"]
    fn message_file_is_one_the_launcher_shows() {
        let path = std::env::var_os("MANDY_MESSAGE").expect("MANDY_MESSAGE names the file to check");
        let (file, start, end) = checked(&std::fs::read(path).unwrap(), &Known::default()).unwrap();
        println!("ok: {} (start {start:?}, end {end:?}), in {:?}", file.id, file.title.keys().collect::<Vec<_>>());
    }
}
