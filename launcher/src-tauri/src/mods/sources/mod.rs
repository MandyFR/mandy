//! Sources of mods the player adds: a catalogue anyone can write (docs/mod-sources.md), the releases of a GitHub repository, or an RSS or Atom feed.
//!
//! - The launcher comes with none, and names none. Nothing is asked of the web before the player adds one, and then only on their click.
//! - What is asked, and what is not, is in `net.rs`; what is understood of the answer in `read.rs`.
//! - A file is downloaded to the launcher's own folder ([`FETCHED`]), at most [`MOST_FILE`] bytes of it, and has to have the SHA-256 the source tells,
//!   where it tells one. It then goes the way of every mod the player brings: looked at, shown, and put in the mods folder only on their yes
//!   (`mods/import.rs`). Nobody of the project checked it.
//!
//! Adapted from a GPL-3.0-or-later launcher (docs/credits.md).

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

use anyhow::{Context, Result, ensure};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

mod net;
mod read;
mod robots;

use net::Net;
pub use read::Offer;

/// The player's list, in the launcher's folder.
const LIST: &str = "mod-sources.json";
/// Where a file waits while the player is asked about it.
const FETCHED: &str = "mods-fetched";
const MOST_FILE: u64 = 512 * 1024 * 1024;
const MOST_SOURCES: usize = 50;
/// The parts of a long catalogue that are read.
const MOST_PARTS: usize = 10;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Source {
    pub url: String,
    /// What it calls itself, or its address.
    pub name: String,
}

/// What a source offered when it was read last: a file is downloaded from here, never from an address the window gives.
static SEEN: Mutex<Option<(String, Vec<Offer>)>> = Mutex::new(None);

fn seen() -> MutexGuard<'static, Option<(String, Vec<Offer>)>> {
    SEEN.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn list(base: &Path) -> Result<Vec<Source>> {
    match fs::read(base.join(LIST)) {
        Ok(bytes) => serde_json::from_slice(&bytes).context("The list of mod sources cannot be read"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error).context("The list of mod sources cannot be read"),
    }
}

fn save(base: &Path, sources: &[Source]) -> Result<()> {
    crate::settings::atomic_write(&base.join(LIST), &serde_json::to_vec_pretty(sources)?)
}

/// Reads the source at `url` and gives its name with what it offers.
fn ask(net: &Net, url: &Url) -> Result<(String, Vec<Offer>)> {
    let first = match read::repository(url) {
        Some(endpoint) => read::releases(url, &net.page(&endpoint)?.1)?,
        None => {
            let (at, body) = net.page(url)?;
            read::list(&at, &body)?
        }
    };
    let (name, mut offers, mut next) = (first.name, first.offers, first.next);
    for _ in 1..MOST_PARTS {
        let Some(url) = next.take() else { break };
        let (at, body) = net.page(&url)?;
        let part = read::list(&at, &body)?;
        offers.extend(part.offers);
        next = part.next;
    }
    // The first of an id counts: the window tells them apart by it.
    let mut known = std::collections::HashSet::new();
    offers.retain(|offer| known.insert(offer.id.clone()));
    Ok((if name.is_empty() { url.host_str().unwrap_or_default().to_owned() } else { name }, offers))
}

/// Adds the source at the address the player typed, once it was read; gives its address.
pub fn add(base: &Path, text: &str) -> Result<String> {
    add_by(&Net::new()?, base, net::typed(text)?)
}

fn add_by(net: &Net, base: &Path, url: Url) -> Result<String> {
    let mut sources = list(base)?;
    ensure!(sources.len() < MOST_SOURCES, "There are {MOST_SOURCES} sources already");
    let (name, offers) = ask(net, &url)?;
    let url = String::from(url);
    if !sources.iter().any(|source| source.url == url) {
        sources.push(Source { url: url.clone(), name });
        save(base, &sources)?;
    }
    *seen() = Some((url.clone(), offers));
    Ok(url)
}

/// Takes a source off the list; the mods that came from it stay.
pub fn remove(base: &Path, url: &str) -> Result<Vec<Source>> {
    let mut sources = list(base)?;
    sources.retain(|source| source.url != url);
    save(base, &sources)?;
    Ok(sources)
}

/// What a source of the list offers: asked now, or, with `again` false, as it was read last.
pub fn offers(base: &Path, url: &str, again: bool) -> Result<Vec<Offer>> {
    ensure!(list(base)?.iter().any(|source| source.url == url), "That source is not in the list");
    if let Some((_, offers)) = seen().as_ref().filter(|(of, _)| !again && of == url) {
        return Ok(offers.clone());
    }
    let (_, offers) = ask(&Net::new()?, &net::typed(url)?)?;
    *seen() = Some((url.to_owned(), offers.clone()));
    Ok(offers)
}

fn offer(url: &str, id: &str) -> Result<Offer> {
    let seen = seen();
    let (_, offers) = seen.as_ref().filter(|(of, _)| of == url).context("That source was not read")?;
    offers.iter().find(|offer| offer.id == id).cloned().context("The source does not offer that mod")
}

/// The page of a mod a source offers, to be opened in the browser.
pub fn page(url: &str, id: &str) -> Result<String> {
    let page = offer(url, id)?.page.context("The source names no page for that mod")?;
    net::check(&Url::parse(&page)?)?;
    Ok(page)
}

/// Downloads the file of a mod a source offers, and gives where it is: it is to be looked at like any mod the player brings.
pub fn fetch(base: &Path, url: &str, id: &str, shown: &mut dyn FnMut(u64, Option<u64>)) -> Result<PathBuf> {
    fetch_by(&Net::new()?, base, url, id, shown)
}

fn fetch_by(net: &Net, base: &Path, url: &str, id: &str, shown: &mut dyn FnMut(u64, Option<u64>)) -> Result<PathBuf> {
    let asset = offer(url, id)?.file.context("The source has no file of that mod for the launcher")?;
    tidy(base);
    let folder = base.join(FETCHED);
    fs::create_dir_all(&folder).with_context(|| format!("Creating {}", folder.display()))?;
    let path = folder.join(&asset.name);
    let done = (|| {
        let mut out = Counted { file: fs::File::create(&path)?, hash: Sha256::new() };
        net.file(&asset.url, &mut out, MOST_FILE, shown)?;
        if let Some(wanted) = &asset.sha256 {
            let found = format!("{:x}", out.hash.finalize());
            ensure!(*wanted == found, "[source-hash] The file is not the one its source describes: {found} instead of {wanted}");
        }
        Ok(())
    })();
    if done.is_err() {
        tidy(base);
    }
    done.map(|()| path)
}

/// Takes away the file that waited for an answer.
pub fn tidy(base: &Path) {
    let _ = fs::remove_dir_all(base.join(FETCHED));
}

struct Counted {
    file: fs::File,
    hash: Sha256,
}

impl std::io::Write for Counted {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let written = self.file.write(bytes)?;
        self.hash.update(&bytes[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::Arc,
    };

    /// A site on this PC: what it answers at each path, and what it was asked.
    fn site(pages: impl Fn(&str) -> Vec<(&'static str, String)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (pages, asked) = (pages(&address), Arc::new(Mutex::new(Vec::new())));
        let log = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
                let path = lines.next().unwrap_or_default().split(' ').nth(1).unwrap_or_default().to_owned();
                lines.take_while(|line| !line.is_empty()).for_each(drop);
                log.lock().unwrap().push(path.clone());
                let found = pages.iter().find(|(at, _)| *at == path).map(|(_, answer)| answer.clone());
                let answer = found.unwrap_or_else(|| "404 No\r\nContent-Length: 0\r\n\r\n".into());
                let _ = write!(stream, "HTTP/1.1 {}", answer.replacen("\r\n", "\r\nConnection: close\r\n", 1));
            }
        });
        (address, asked)
    }

    fn page(body: &str) -> String {
        format!("200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len())
    }

    /// What is kept of the source read last is one for the whole program.
    static ONE: Mutex<()> = Mutex::new(());

    #[test]
    fn a_source_is_read_then_a_file_of_it_downloaded_and_checked() {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path();
        let good = format!("{:x}", Sha256::digest(b"a mod"));
        let (site, asked) = site(|_| {
            let mods = format!(
                r#"{{"name":"Mine","next":"more.json","mods":[{{"id":"good","title":"Good","download_url":"good.dll","sha256":"{good}"}},
                {{"id":"bad","title":"Bad","download_url":"good.dll","sha256":"{}"}},{{"id":"gate","title":"Gate","download_url":"gate.zip"}}]}}"#,
                "0".repeat(64)
            );
            vec![
                ("/list.json", page(&mods)),
                ("/more.json", page(r#"{"mods":[{"id":"more","title":"More"},{"id":"good","title":"Another"}]}"#)),
                ("/good.dll", "302 Found\r\nLocation: /files/good.dll\r\nContent-Length: 0\r\n\r\n".into()),
                ("/files/good.dll", page("a mod")),
                ("/gate.zip", "200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: 2\r\n\r\nhi".into()),
            ]
        });
        let net = Net::of_a_test();
        assert!(list(base).unwrap().is_empty(), "the launcher comes with none");
        let url = add_by(&net, base, Url::parse(&format!("{site}/list.json")).unwrap()).unwrap();
        assert_eq!(list(base).unwrap(), [Source { url: url.clone(), name: "Mine".into() }]);
        let titles: Vec<String> = offers(base, &url, false).unwrap().into_iter().map(|offer| offer.title).collect();
        assert_eq!(titles, ["Good", "Bad", "Gate", "More"]);
        assert!(!asked.lock().unwrap().iter().any(|path| path.ends_with(".dll")), "no file before it is asked for");

        let mut progress = Vec::new();
        let file = fetch_by(&net, base, &url, "good", &mut |done, total| progress.push((done, total))).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"a mod");
        assert_eq!(progress, [(5, Some(5))]);
        for (id, code) in [("bad", "[source-hash]"), ("gate", "[source-person]")] {
            let error = fetch_by(&net, base, &url, id, &mut |_, _| {}).unwrap_err().to_string();
            assert!(error.starts_with(code), "{error}");
            assert!(!base.join(FETCHED).exists(), "{id}: nothing stays of it");
        }
        assert!(fetch_by(&net, base, &url, "more", &mut |_, _| {}).is_err(), "it has no file");
        assert!(fetch_by(&net, base, "https://other.example/", "good", &mut |_, _| {}).is_err(), "not the source that was read");
        assert!(remove(base, &url).unwrap().is_empty());
        assert!(offers(base, &url, false).is_err());
    }

    #[test]
    fn what_a_site_does_not_let_programs_read_is_not_read() {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let temp = tempfile::tempdir().unwrap();
        let (site, asked) = site(|_| {
            vec![
                ("/robots.txt", page("User-agent: *\nDisallow: /private/\n")),
                ("/private/list.json", page(r#"{"mods":[]}"#)),
                ("/there.json", "302 Found\r\nLocation: /private/list.json\r\nContent-Length: 0\r\n\r\n".into()),
                ("/home.json", "302 Found\r\nLocation: https://192.168.1.1/\r\nContent-Length: 0\r\n\r\n".into()),
                ("/busy.json", "429 Slow down\r\nRetry-After: 60\r\nContent-Length: 0\r\n\r\n".into()),
            ]
        });
        let add = |path: &str| {
            let url = Url::parse(&format!("{site}{path}")).unwrap();
            add_by(&Net::of_a_test(), temp.path(), url).unwrap_err().to_string()
        };
        assert!(add("/private/list.json").starts_with("[source-robots]"));
        assert!(add("/there.json").starts_with("[source-robots]"), "nor by a redirect");
        assert!(add("/home.json").starts_with("[source-address]"), "nor into the player's network");
        assert!(add("/none.json").starts_with("[source-gone]"));
        assert!(add("/busy.json").starts_with("[source-busy]"));
        let before = asked.lock().unwrap().len();
        assert!(add("/there.json").starts_with("[source-busy]"));
        assert_eq!(asked.lock().unwrap().len(), before, "it is left alone for the time it said");
        assert!(!asked.lock().unwrap().iter().any(|path| path.starts_with("/private/")));
        assert!(list(temp.path()).unwrap().is_empty(), "a source that could not be read is not added");
    }
}
