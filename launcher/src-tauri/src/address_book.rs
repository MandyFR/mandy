//! Where Mandy is now, for the day its site or its GitHub page is gone: a small file, the same at several places that have
//! nothing to do with each other, with the latest version, its zip's size and SHA-256, where to download it, and where
//! this same file is read again: the places renew themselves, the program holds only the first ones.
//! docs/where-is-mandy.md says how to write one.
//!
//! It is not signed; what guards it is agreement. All the places are read at once. Their answers are grouped by what they
//! say (the version, its size and SHA-256, the hosts, those gone), and each group counts its [`voice`]s, which are who
//! speaks and not addresses: with [`VOICES`] of them or more, the book is taken and kept; with fewer, the last one kept
//! stays. One place alone is never enough, whatever it says. A book whose `seq` is lower than the kept one's is not taken.
//!
//! The book decides which version is offered (`updater.rs`). The places that publish releases are asked too, for the day
//! no book is agreed on or one was forgotten.
//!
//! Under one name everywhere, a search would find every place at once, the spare ones first of all. So the list may give
//! the file a name of its own at each place, and what is there may be scrambled (`scramble.rs`). The plain file under its
//! old name ([`FILE`]) is still read, everywhere: the launchers up to 2.2.0 know no other.
//!
//! A place taken over does more harm than a dead one: `gone` names the hosts that are no longer Mandy's. From then on they
//! are not read, not counted, not asked for a release, not downloaded from and not linked to, those of the program's list
//! included ([`Known::is_gone`]), from the first moment of the next start. A later book can take one back.
//!
//! No address of Mandy is in the repository: [`PROGRAM`] comes from a file given when the launcher is built. Nothing waits
//! for any of this, and nothing is blocked without it.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::Path,
    sync::Mutex,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    message,
    place::{self, Place, Program, host},
    scramble,
    seal::Seal,
    settings, stats,
    updater::{self, Log},
};

/// The places the program starts from, and the pages a message may open: from the file MANDY_BOOK_PLACES names when the
/// launcher is built (`build.rs`), none without it. Those that publish releases can be named in a log; nothing the launcher
/// writes or sends names the others ([`unsaid`], `scrub.rs`). The tests have a made-up list, unless they are asked to go to
/// the real places (`--features real-places`).
#[cfg(any(not(test), feature = "real-places"))]
const PROGRAM: Program = include!(concat!(env!("OUT_DIR"), "/book_places.rs"));
#[cfg(all(test, not(feature = "real-places")))]
const PROGRAM: Program = tests::PROGRAM;

/// The book's name at a place that has no other for it, and that of the last one agreed on, in the launcher's own folder.
pub(crate) const FILE: &str = "where-is-mandy.json";

/// Who speaks at an address: the voice the list gives to its site, else the site itself.
fn voice(address: &str) -> Option<&str> {
    let site = place::site(address)?;
    let listed = PROGRAM.places.iter().find(|place| place::site(place.folder) == Some(site));
    Some(listed.and_then(|place| place.voice).unwrap_or(site))
}

/// The repository whose releases are Mandy's: on GitHub, or on the forge.
pub(crate) fn repository(github: bool) -> Option<&'static str> {
    PROGRAM.places.iter().filter_map(|place| place.releases).find(|repository| place::on_github(repository) == github)
}

/// How many voices make an agreement.
const VOICES: usize = 2;
/// How long a site that no book named before waits, once agreed on, before a zip is downloaded from it: time for somebody
/// to see a book that is not Mandy's.
const NEW_HOST_WAITS: Duration = Duration::ZERO;
const MAX_ADDRESSES: usize = 8;
const MAX_GONE: usize = 16;
const TIMEOUT: Duration = Duration::from_secs(8);

/// The file. A field this launcher does not know is left aside: a later one may add some.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct Book {
    /// It only grows: one more for each new book.
    seq: u64,
    pub version: String,
    pub size: u64,
    pub sha256: String,
    /// Where mandy-win64.zip of this version is, in the order to try them.
    hosts: Vec<String>,
    /// The folders this file is read from, besides the program's.
    #[serde(default)]
    books: Vec<String>,
    /// The same, each the whole address of the file, whatever its name. In a field of its own: a launcher up to 2.2.0
    /// refuses a book whose `books` has anything but folders.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    files: Vec<String>,
    /// The hosts that are no longer Mandy's: a name takes all that is under it, `github.com` Mandy's page there.
    #[serde(default)]
    gone: Vec<String>,
    /// The same for a launcher from 2.2.8 on, which goes by this one where it is there: an account or a repository lost is
    /// not the whole site ([`place::can_be_gone`]). The launchers before refuse a book whose `gone` has an address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gone_links: Option<Vec<String>>,
    /// The SHA-256 of the team's message of now, as its text is (`message.rs`): a launcher that has a key shows no other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}

impl Book {
    /// The file in `bytes`, whole, or why not.
    fn read(bytes: &[u8]) -> Result<Self> {
        let mut book: Self = serde_json::from_slice(settings::without_bom(&scramble::plain(bytes)))?;
        ensure!(updater::is_version(&book.version), "its version is not one");
        ensure!((1..=updater::MAX_RELEASE_ZIP).contains(&book.size), "{} bytes is no size for {}", book.size, updater::ASSET_NAME);
        book.sha256 = updater::sha256_of(&book.sha256).context("its SHA-256 is not one")?;
        ensure!((1..=MAX_ADDRESSES).contains(&book.hosts.len()), "it has {} hosts", book.hosts.len());
        ensure!(book.books.len() <= MAX_ADDRESSES && book.files.len() <= MAX_ADDRESSES, "it has too many books");
        book.message = book.message.map(|sum| updater::sha256_of(&sum).context("the SHA-256 of its message is not one")).transpose()?;
        let zip = |address: &String| host(address).is_some() && address.ends_with(".zip");
        ensure!(book.hosts.iter().all(zip), "one of its hosts is not the address of a zip");
        let folder = |address: &String| host(address).is_some() && address.ends_with('/');
        ensure!(book.books.iter().all(folder), "one of its books is not the address of a folder");
        let file = |address: &String| host(address).is_some() && !address.ends_with('/');
        ensure!(book.files.iter().all(file), "one of its files is not the address of a file");
        if let Some(links) = book.gone_links.take() {
            book.gone = links;
        }
        ensure!(book.gone.len() <= MAX_GONE, "it has {} hosts gone", book.gone.len());
        ensure!(book.gone.iter().all(|of| place::can_be_gone(of)), "one of its hosts gone is neither the name of a host nor an address there");
        ensure!(!book.hosts.iter().all(|address| place::is_gone(address, &book.gone)), "all its hosts are gone");
        // Said in any order, it is the same.
        book.gone.sort();
        book.gone.dedup();
        Ok(book)
    }

    fn says_the_same(&self, other: &Self) -> bool {
        let said = |book: &Self| (book.version.clone(), book.size, book.sha256.clone(), book.hosts.clone(), book.gone.clone());
        said(self) == said(other)
    }
}

/// What the places say together (`said`: where each file was read, and the file): the book that enough voices give, the
/// one of the highest `seq` when several are; none when two books have that same one. Its `seq` is one that enough voices
/// reach, and its places are those that enough voices name, so that one of them alone can neither raise the first nor add
/// to the others.
///
/// A host that a book says is gone has no voice in it. When it is the one that writes to others (the first place of a
/// voice), and was not known to be gone (`gone`: those of the last book), neither have they.
fn agreed(said: &[(String, Book)], gone: &[String]) -> Option<Book> {
    let mut found: Vec<Book> = Vec::new();
    for (_, book) in said {
        let heard = |at: &str| {
            let writer = PROGRAM.places.iter().find(|place| place.voice.is_some() && place.voice == voice(at));
            let goes = |writer: &str| place::is_gone(writer, &book.gone) && !place::is_gone(writer, gone);
            !place::is_gone(at, &book.gone) && !writer.is_some_and(|writer| goes(writer.folder))
        };
        let group = |more: &dyn Fn(&Book) -> bool| {
            let same = said.iter().filter(|(at, other)| heard(at) && other.says_the_same(book) && more(other));
            same.filter_map(|(at, _)| voice(at)).collect::<BTreeSet<_>>().len() >= VOICES
        };
        if !group(&|_| true) || found.iter().any(|one| one.says_the_same(book)) {
            continue;
        }
        let in_group = || said.iter().map(|(_, other)| other).filter(|other| other.says_the_same(book));
        let seq = in_group().map(|one| one.seq).filter(|seq| group(&|other| other.seq >= *seq)).max()?;
        let named = |of: fn(&Book) -> &Vec<String>| {
            let mut named: Vec<String> = Vec::new();
            for address in in_group().flat_map(of) {
                if !named.contains(address) && group(&|other| of(other).contains(address)) {
                    named.push(address.clone());
                }
            }
            named.truncate(MAX_ADDRESSES);
            named
        };
        found.push(Book { seq, books: named(|book| &book.books), files: named(|book| &book.files), ..book.clone() });
    }
    let last = found.iter().map(|book| book.seq).max()?;
    let mut newest = found.into_iter().filter(|book| book.seq == last);
    newest.next().filter(|_| newest.next().is_none())
}

fn sha256(of: &[u8]) -> String {
    format!("{:x}", Sha256::digest(of))
}

/// What is known of the book at a launch.
#[derive(Clone, Debug, Default)]
pub(crate) struct Known {
    book: Option<Book>,
    /// Since when each site of a book is known, in seconds since 1970.
    since: BTreeMap<String, u64>,
    /// The places agreed on it just now; otherwise it is the last one they agreed on.
    pub fresh: bool,
    /// The signature the book came with, for a launcher that has a key.
    seal: Option<Seal>,
    /// This launcher has a key: what is not signed counts for nothing, not even what every place says.
    pub signed_only: bool,
}

impl Known {
    pub fn book(&self) -> Option<&Book> {
        self.book.as_ref()
    }

    /// Whether `text` is the team's message, as far as the book says: any is, for a launcher without a key.
    pub fn vouches_for(&self, text: &[u8]) -> bool {
        !self.signed_only || self.book.as_ref().and_then(|book| book.message.as_ref()).is_some_and(|sum| *sum == sha256(text))
    }

    /// The hosts that are no longer Mandy's.
    pub fn gone(&self) -> &[String] {
        self.book.as_ref().map_or(&[], |book| &book.gone)
    }

    /// Whether an address of Mandy is on a host that is no longer its own, even one written in the program.
    pub fn is_gone(&self, address: &str) -> bool {
        place::is_gone(address, self.gone())
    }

    /// The addresses to download the book's version from; the program may not know them.
    pub fn downloads(&self) -> Vec<String> {
        self.downloads_after(NEW_HOST_WAITS, stats::now())
    }

    /// Those of a site known for less than `wait` are left out.
    fn downloads_after(&self, wait: Duration, now: u64) -> Vec<String> {
        let waited = |site: &str| self.since.get(site).is_none_or(|since| now.saturating_sub(*since) >= wait.as_secs());
        let hosts = self.book.iter().flat_map(|book| &book.hosts);
        hosts.filter(|address| !self.is_gone(address) && host(address).is_some_and(waited)).cloned().collect()
    }

    /// Mandy's repositories: those the book downloads from, then those of the program's list.
    pub fn repositories(&self) -> Vec<String> {
        let mut all: Vec<String> = Vec::new();
        let of_book = self.downloads().into_iter().filter_map(|zip| Some(zip.split_once("/releases/download/")?.0.to_owned()));
        for one in of_book.chain([false, true].into_iter().filter_map(repository).map(str::to_owned)) {
            if !self.is_gone(&one) && !all.contains(&one) {
                all.push(one);
            }
        }
        all
    }

    /// Where Mandy is as far as this launcher knows, for the player to read: where the book downloads from, else the
    /// repositories of the program's list. Nothing, for a launcher built without the list.
    pub fn shown(&self) -> Vec<String> {
        let mut shown: Vec<String> = Vec::new();
        for zip in self.downloads() {
            let site = zip.split_once("/releases/download/").map_or_else(|| host(&zip), |(repository, _)| repository.strip_prefix("https://"));
            let hidden = hidden_hosts().any(|hidden| host(&zip) == Some(hidden));
            if let Some(site) = site.filter(|site| !hidden && !shown.iter().any(|known| known == site)) {
                shown.push(site.to_owned());
            }
        }
        if shown.is_empty() {
            shown = self.repositories().iter().filter_map(|one| one.strip_prefix("https://")).map(str::to_owned).collect();
        }
        shown
    }

    /// Whether `url` is a page of Mandy: under its repositories' team, or one of the program's links.
    pub fn is_page(&self, url: &str) -> bool {
        let teams = self.repositories().into_iter().filter_map(|one| one.rsplit_once('/').map(|(team, _)| format!("{team}/")));
        let under = |start: &str, page: bool| {
            url.strip_prefix(start).is_some_and(|rest| (page && rest.is_empty()) || rest.split('/').all(place::plain_name))
        };
        let link = |link: &&str| under(link, true) || Some(url) == link.strip_suffix('/');
        !self.is_gone(url) && (teams.into_iter().any(|team| under(&team, false)) || PROGRAM.links.iter().any(link))
    }
}

/// Whether this launcher has nowhere to look for Mandy: built without the list, and no book was ever kept.
pub(crate) fn nowhere(base: &Path) -> bool {
    PROGRAM.places.is_empty() && last(base).book.is_none()
}

/// What to go by after the last book agreed on (`kept`) and what the places say now: never one with a lower `seq`, and,
/// with a key, none that says something else under the same one: which of the two is the old one cannot be told.
fn settle(kept: Known, now: Option<Book>, seal: Option<Seal>, at: u64) -> Known {
    let newer = |now: &Book| {
        kept.book.as_ref().is_none_or(|book| now.seq > book.seq || now.seq == book.seq && (!kept.signed_only || now == book))
    };
    let Some(now) = now.filter(newer) else {
        return Known { fresh: false, ..kept };
    };
    let since = now.hosts.iter().filter_map(|address| host(address)).map(|site| {
        (site.to_owned(), kept.since.get(site).copied().unwrap_or(at))
    });
    Known { since: since.collect(), book: Some(now), fresh: true, seal, signed_only: kept.signed_only }
}

/// What is kept of the last agreement.
#[derive(Deserialize, Serialize)]
struct Kept {
    book: serde_json::Value,
    #[serde(default)]
    since: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seal: Option<Seal>,
}

/// The last book agreed on, without asking anybody; one that is not as it should be is none.
pub(crate) fn last(base: &Path) -> Known {
    last_of(PROGRAM.keys, base)
}

/// The same for a launcher that has `keys`: a book kept by one that had none is none, whatever its `seq`.
fn last_of(keys: &[&str], base: &Path) -> Known {
    let signed_only = !keys.is_empty();
    let read = || {
        let kept: Kept = serde_json::from_slice(&fs::read(base.join(FILE)).ok()?).ok()?;
        let book = if signed_only { kept.seal.as_ref()?.open(keys).ok()? } else { kept.book.to_string().into_bytes() };
        Some(Known { book: Some(Book::read(&book).ok()?), since: kept.since, fresh: false, seal: kept.seal, signed_only })
    };
    read().unwrap_or(Known { signed_only, ..Known::default() })
}

fn keep(base: &Path, known: &Known) -> Result<()> {
    let kept = Kept { book: serde_json::to_value(&known.book)?, since: known.since.clone(), seal: known.seal.clone() };
    let mut file = tempfile::NamedTempFile::new_in(base)?;
    file.write_all(&serde_json::to_vec_pretty(&kept)?)?;
    file.persist(base.join(FILE))?;
    Ok(())
}

/// A place to read: its address, and the files to ask there, in turn until one is there.
#[derive(Clone, Debug, PartialEq)]
struct Spot {
    at: String,
    files: Vec<String>,
}

impl Spot {
    /// A folder where the file `old` may have a name of its own, `new`. The old one is asked for after it.
    fn folder(folder: &str, new: Option<&str>, old: &str) -> Self {
        Self { at: folder.to_owned(), files: new.into_iter().chain([old]).map(|name| format!("{folder}{name}")).collect() }
    }

    fn listed(place: &Place) -> Self {
        Self::folder(place.folder, place.book, FILE)
    }
}

/// The places to read: the program's (and `more`), then those of the last book, without those on a host that is gone.
fn spots(more: &[Spot], kept: &Known) -> Vec<Spot> {
    let mut all: Vec<Spot> = PROGRAM.places.iter().map(Spot::listed).chain(more.iter().cloned()).collect();
    if let Some(book) = &kept.book {
        let folders = book.books.iter().map(|folder| Spot::folder(folder, None, FILE));
        for spot in folders.chain(book.files.iter().map(|file| Spot { at: file.clone(), files: vec![file.clone()] })) {
            // (A file of a place that is there already is asked for already.)
            if !all.iter().any(|known| known.at == spot.at || known.files.contains(&spot.at)) {
                all.push(spot);
            }
        }
    }
    all.retain(|spot| !kept.is_gone(&spot.at));
    all
}

/// Whether enough voices are left to agree on a book after this one (`voices`). Without them nothing could ever be said
/// again, not even that a host is back.
fn leaves_enough(more: &[Spot], book: &Book, voices: usize) -> bool {
    let after = spots(more, &Known { book: Some(book.clone()), ..Known::default() });
    after.iter().filter_map(|spot| voice(&spot.at)).collect::<BTreeSet<_>>().len() >= voices
}

/// The addresses of the team's message, `file` where it has no other name: at the program's places, then in the folders of
/// the last book.
pub(crate) fn addresses(base: &Path, file: &str) -> Vec<String> {
    let kept = last(base);
    let mut all: Vec<Spot> = PROGRAM.places.iter().map(|place| Spot::folder(place.folder, place.message, file)).collect();
    for folder in kept.book.iter().flat_map(|book| &book.books) {
        if !all.iter().any(|spot| spot.at == *folder) {
            all.push(Spot::folder(folder, None, file));
        }
    }
    all.into_iter().filter(|spot| !kept.is_gone(&spot.at)).flat_map(|spot| spot.files).collect()
}

/// The address of `path` at the relay, which counts the games (`live_count.rs`) and takes the bug reports (`report.rs`);
/// `None` for a launcher built without one.
pub(crate) fn relay(path: &str) -> Option<String> {
    PROGRAM.relay.map(|relay| format!("{relay}{path}"))
}

/// The hosts of the places that publish no release, and the relay's, which nobody has to know: a report leaves them out
/// (`scrub.rs`).
pub(crate) fn hidden_hosts() -> impl Iterator<Item = &'static str> {
    let places = PROGRAM.places.iter().filter(|place| place.releases.is_none()).map(|place| place.folder);
    places.chain(PROGRAM.relay).filter_map(host)
}

/// Whether an address is at a place that publishes releases: a log may name it.
pub(crate) fn is_public(address: &str) -> bool {
    PROGRAM.places.iter().any(|place| place.releases.is_some() && address.starts_with(place.folder))
}

/// `text` without the names of the other places, for a log.
pub(crate) fn unsaid(text: &str) -> String {
    hidden_hosts().fold(text.to_owned(), |text, host| text.replace(host, "<place>"))
}

/// Reads the book at every place at the same time, keeps what they agree on, and gives what to go by.
pub(crate) fn current(base: &Path, log: Log<'_>) -> Known {
    current_with(base, &[], log, &|url| message::fetch(url, TIMEOUT))
}

fn current_with(base: &Path, more: &[Spot], log: Log<'_>, fetch: &(dyn Fn(&str) -> Result<Option<Vec<u8>>> + Sync)) -> Known {
    current_of(PROGRAM.keys, base, more, log, fetch)
}

/// The book in a file of a place, and its signature for a launcher that has `keys`: one that is not signed is an error.
fn read_file(keys: &[&str], bytes: &[u8]) -> Result<(Book, Option<Seal>)> {
    if keys.is_empty() {
        return Ok((Book::read(bytes)?, None));
    }
    let seal = Seal::read(&scramble::plain(bytes))?;
    Ok((Book::read(&seal.open(keys)?)?, Some(seal)))
}

/// One reading at a time chooses and keeps: two run at once at the start, and the one that ends last must see what the
/// other kept. Never held while a place is asked.
static CHOOSING: Mutex<()> = Mutex::new(());

/// The same for a launcher that has `keys`. With one, a signed book needs no second voice: the last of those read is it.
/// Of two with the same `seq`: the one kept, else that of the first place of the list that answers.
fn current_of(keys: &[&str], base: &Path, more: &[Spot], log: Log<'_>, fetch: &(dyn Fn(&str) -> Result<Option<Vec<u8>>> + Sync)) -> Known {
    let voices = if keys.is_empty() { VOICES } else { 1 };
    let spots = spots(more, &last_of(keys, base));
    // The first file that is there: when it is no good, the old name does not stand in for it.
    let ask = |spot: &Spot| spot.files.iter().map(|file| fetch(file)).find(|answer| !matches!(answer, Ok(None))).unwrap_or(Ok(None));
    let answers: Vec<_> = std::thread::scope(|scope| {
        let asked: Vec<_> = spots.iter().map(|spot| scope.spawn(move || ask(spot))).collect();
        asked.into_iter().map(|one| one.join().unwrap_or(Ok(None))).collect()
    });
    let _one = CHOOSING.lock().unwrap_or_else(|e| e.into_inner());
    // Read now: another reading may have kept a book while this one waited for its places.
    let kept = last_of(keys, base);
    let (mut said, mut signed) = (Vec::new(), None::<(Book, Seal)>);
    for (Spot { at, .. }, answer) in spots.into_iter().zip(answers) {
        let public = is_public(&at);
        let place = if public { host(&at).unwrap_or_default().to_owned() } else { "another place".to_owned() };
        // No file there: there is no book yet, or that place is no longer Mandy's.
        match answer.and_then(|bytes| bytes.map(|bytes| read_file(keys, &bytes)).transpose()) {
            Ok(Some((book, seal))) => {
                log(&format!("Where Mandy is, {place}: book {}, v{} ({})", book.seq, book.version, book.sha256));
                if let Some(seal) = seal {
                    let as_kept = kept.book.as_ref() == Some(&book);
                    if !as_kept && kept.book.as_ref().is_some_and(|kept| kept.seq == book.seq) {
                        log(&format!("Where Mandy is, {place}: book {} says something else than the one kept, which stays: \
                            a new book needs a higher seq", book.seq));
                    }
                    if signed.as_ref().is_none_or(|(other, _)| book.seq > other.seq || book.seq == other.seq && as_kept) {
                        signed = Some((book.clone(), seal));
                    }
                }
                said.push((at, book));
            }
            Ok(None) => {}
            Err(error) if public => log(&format!("Where Mandy is, {place}: {error:#}")),
            // An error can name the address.
            Err(_) => log(&format!("Where Mandy is, {place}: no answer, or no good file")),
        }
    }
    let mut now = match &signed {
        Some((book, _)) => Some(book.clone()),
        None => agreed(&said, kept.gone()),
    };
    if now.as_ref().is_some_and(|book| !book.gone.is_empty() && !leaves_enough(more, book, voices)) {
        log(&format!("Where Mandy is: a book that leaves fewer than {voices} places able to agree is refused"));
        now = None;
    }
    let known = settle(kept, now, signed.map(|(_, seal)| seal), stats::now());
    if known.fresh {
        if !known.gone().is_empty() {
            // (Of an account its site alone: whose it was is not for a log.)
            let gone: Vec<String> = known.gone().iter().map(|of| host(of).map_or_else(|| of.clone(), |site| format!("an account of {site}"))).collect();
            log(&format!("Where Mandy is: no longer at {}", gone.join(", ")));
        }
        if let Err(error) = keep(base, &known) {
            log(&format!("Where Mandy is was not kept: {error:#}"));
        }
    } else if !said.is_empty() && !keys.is_empty() {
        log("Where Mandy is: the last signed book stays");
    } else if !said.is_empty() {
        log(&format!("Where Mandy is: no {VOICES} places agree on a new book, the last one agreed on stays"));
    }
    known
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        place::{List, Listed},
        scramble::tests::scrambled,
        seal::tests::{key, sealed},
    };

    /// The program's list in the tests: a forge that writes to GitHub, both with releases, and a page.
    #[cfg_attr(feature = "real-places", allow(dead_code))]
    pub(super) const PROGRAM: Program = Program {
        places: &[
            Place {
                folder: FORGE,
                book: None,
                message: None,
                voice: Some("forge"),
                releases: Some("https://git.forge.example/Mandy/Mandy"),
            },
            Place {
                folder: GITHUB,
                book: None,
                message: None,
                voice: Some("forge"),
                releases: Some("https://github.com/sample-team/mandy"),
            },
        ],
        links: &["https://forge.example/"],
        relay: Some("https://relay.example/"),
        keys: &[],
    };

    const FORGE: &str = "https://git.forge.example/Mandy/Mandy/raw/branch/news/";
    const GITHUB: &str = "https://raw.githubusercontent.com/sample-team/mandy/news/";
    const ONE: &str = "https://files.one.example/mandy/";
    const TWO: &str = "https://two.example/";
    const THREE: &str = "https://three.example/";

    /// Places that are not in this list, their file under its old name.
    fn also(folders: &[&str]) -> Vec<Spot> {
        folders.iter().map(|folder| Spot::folder(folder, None, FILE)).collect()
    }

    fn sha(of: &str) -> String {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(of))
    }

    /// The book `seq` of `version`, its zip being `zip`, to download from `hosts`.
    fn book(seq: u64, version: &str, zip: &str, hosts: &[&str]) -> Book {
        let hosts = hosts.iter().map(|address| (*address).to_owned()).collect();
        Book { seq, version: version.into(), size: 100, sha256: sha(zip), hosts, books: vec![], files: vec![], gone: vec![], gone_links: None, message: None }
    }

    /// What the tests of `updater.rs` go by.
    pub(crate) fn known(version: &str, sha256: &str, hosts: &[&str], fresh: bool) -> Known {
        Known { book: Some(Book { sha256: sha256.into(), ..book(1, version, "", hosts) }), since: BTreeMap::new(), fresh, ..Known::default() }
    }

    /// The same, some hosts being gone.
    pub(crate) fn known_without(gone: &[&str], version: &str, sha256: &str, hosts: &[&str], fresh: bool) -> Known {
        let mut known = known(version, sha256, hosts, fresh);
        known.book.as_mut().unwrap().gone = names(gone);
        known
    }

    /// A launch where only the other places answer: with `version`, `sha256` and `zip`, or one of them alone.
    pub(crate) fn first_start(base: &Path, version: &str, sha256: &str, zip: &str) -> Known {
        answered_by(&[ONE, TWO], base, version, sha256, zip)
    }

    pub(crate) fn one_place_alone(base: &Path, version: &str, sha256: &str, zip: &str) -> Known {
        answered_by(&[ONE], base, version, sha256, zip)
    }

    fn answered_by(places: &[&str], base: &Path, version: &str, sha256: &str, zip: &str) -> Known {
        let said = serde_json::to_vec(known(version, sha256, &[zip], true).book().unwrap()).unwrap();
        current_with(base, &also(&[ONE, TWO, THREE]), &|_| {}, &|url| {
            if places.iter().any(|place| url.starts_with(place)) { Ok(Some(said.clone())) } else { Err(anyhow::anyhow!("no answer")) }
        })
    }

    fn names(of: &[&str]) -> Vec<String> {
        of.iter().map(|name| (*name).to_owned()).collect()
    }

    fn say(said: &[(&str, &Book)]) -> Option<Book> {
        say_after(&[], said)
    }

    /// What the places say when the hosts of `gone` were known to be gone.
    fn say_after(gone: &[&str], said: &[(&str, &Book)]) -> Option<Book> {
        agreed(&said.iter().map(|(at, book)| ((*at).to_owned(), (*book).clone())).collect::<Vec<_>>(), &names(gone))
    }

    const NEW: &str = "https://new.example/mandy-win64.zip";
    const EVIL: &str = "https://evil.example/mandy-win64.zip";

    #[test]
    fn two_places_that_say_the_same_are_heard_and_one_alone_never_is() {
        let true_one = book(7, "2.3.0", "zip", &[NEW]);
        for alone in [FORGE, GITHUB, ONE] {
            assert_eq!(say(&[(alone, &true_one)]), None, "{alone}");
        }
        assert_eq!(say(&[(ONE, &true_one), (TWO, &true_one)]), Some(true_one.clone()));
        assert_eq!(say(&[(GITHUB, &true_one), (TWO, &true_one)]), Some(true_one));
        assert_eq!(say(&[]), None);
    }

    /// The list says that the forge writes to GitHub: whoever takes it over speaks there too, and on what copies GitHub.
    #[test]
    fn the_forge_and_its_copies_are_one_voice() {
        let evil = book(9, "9.9.9", "evil", &[EVIL]);
        let copies = [
            FORGE,
            GITHUB,
            "https://forge.example/news/",
            "https://sample-team.github.io/mandy/",
            "https://cdn.jsdelivr.net/gh/sample-team/mandy/",
        ];
        assert_eq!(say(&copies.map(|at| (at, &evil))), None);
        assert!(say(&[(FORGE, &evil), (ONE, &evil)]).is_some());
    }

    #[test]
    fn two_that_lie_the_same_way_on_one_site_are_one_voice() {
        let evil = book(9, "9.9.9", "evil", &[EVIL]);
        assert_eq!(say(&[("https://a.one.example/", &evil), ("https://b.one.example/x/", &evil)]), None);
    }

    /// One that lies changes nothing for the others, whether it says a newer version, another file, another address, or the
    /// same with a `seq` that would hold every book to come.
    #[test]
    fn one_place_that_lies_is_not_heard() {
        let true_one = book(7, "2.3.0", "zip", &[NEW]);
        for lie in [
            book(99, "9.9.9", "evil", &[EVIL]),
            book(7, "2.3.0", "evil", &[NEW]),
            book(7, "2.3.0", "zip", &[EVIL, NEW]),
            book(u64::MAX, "2.3.0", "zip", &[NEW]),
            Book { books: vec!["https://evil.example/".into()], ..true_one.clone() },
        ] {
            for said in [[(THREE, &lie), (ONE, &true_one), (TWO, &true_one)], [(ONE, &true_one), (THREE, &lie), (TWO, &true_one)]] {
                assert_eq!(say(&said).unwrap(), true_one, "{lie:?}");
            }
        }
        // The size is part of what they say.
        let other_size = Book { size: 101, ..true_one.clone() };
        assert_eq!(say(&[(ONE, &true_one), (TWO, &other_size)]), None);
    }

    #[test]
    fn of_two_books_agreed_on_the_last_one_is_taken() {
        let (old, new) = (book(6, "2.2.1", "old", &[NEW]), book(7, "2.3.0", "zip", &[NEW]));
        assert_eq!(say(&[(ONE, &old), (TWO, &old), (THREE, &new), (FORGE, &new)]), Some(new.clone()));
        // A release taken back: a later book gives the version before.
        let back = book(8, "2.2.1", "old", &[NEW]);
        assert_eq!(say(&[(ONE, &new), (TWO, &new), (THREE, &back), (FORGE, &back)]), Some(back));
        // Two against two on the same `seq`: nobody is heard.
        let other = book(7, "2.3.0", "other", &[NEW]);
        assert_eq!(say(&[(ONE, &new), (TWO, &new), (THREE, &other), (FORGE, &other)]), None);
    }

    /// The places a book adds need two voices each, as the rest of it.
    #[test]
    fn a_place_that_one_voice_alone_adds_is_left_out() {
        let mut one = book(7, "2.3.0", "zip", &[NEW]);
        let mut two = one.clone();
        one.books = vec![THREE.into(), "https://evil.example/".into()];
        two.books = vec![THREE.into()];
        assert_eq!(say(&[(ONE, &one), (TWO, &two)]).unwrap().books, [THREE]);
    }

    #[test]
    fn a_book_older_than_the_last_one_is_not_taken() {
        let (old, new) = (book(6, "2.2.1", "old", &[NEW]), book(7, "2.3.0", "zip", &[NEW]));
        let after = |kept: Option<&Book>, now: Option<&Book>| {
            let known = settle(Known { book: kept.cloned(), ..Known::default() }, now.cloned(), None, 0);
            (known.book, known.fresh)
        };
        assert_eq!(after(Some(&new), Some(&old)), (Some(new.clone()), false));
        assert_eq!(after(Some(&old), Some(&new)), (Some(new.clone()), true));
        assert_eq!(after(Some(&new), Some(&new)), (Some(new), true));
        // Nobody answers, or nobody agrees: the last one stays.
        assert_eq!(after(Some(&old), None), (Some(old), false));
        assert_eq!(after(None, None), (None, false));
    }

    /// Room for a wait before a download from a site no book named before; there is none today.
    #[test]
    fn a_new_host_can_be_made_to_wait() {
        const OLD: &str = "https://old.example/mandy-win64.zip";
        let (day, wait) = (24 * 60 * 60, Duration::from_secs(48 * 60 * 60));
        let first = settle(Known::default(), Some(book(1, "2.3.0", "zip", &[OLD])), None, 10 * day);
        let known = settle(first, Some(book(2, "2.4.0", "next", &[NEW, OLD])), None, 20 * day);
        assert_eq!(known.downloads_after(wait, 21 * day), [OLD]);
        assert_eq!(known.downloads_after(wait, 22 * day), [NEW, OLD]);
        assert_eq!(known.downloads_after(NEW_HOST_WAITS, 20 * day), [NEW, OLD]);
    }

    #[test]
    fn a_file_is_taken_whole_or_not_at_all() {
        let good = serde_json::json!({"seq": 7, "version": "2.3.0", "size": 100, "sha256": sha("zip").to_uppercase(),
            "hosts": [NEW], "books": [ONE], "later": true});
        let with = |key: &str, value: serde_json::Value| {
            let mut file = good.clone();
            file[key] = value;
            Book::read(file.to_string().as_bytes())
        };
        assert_eq!(Book::read(good.to_string().as_bytes()).unwrap().sha256, sha("zip"));
        for (key, value) in [
            ("seq", serde_json::json!(-1)),
            ("gone", serde_json::json!(["https://forge.example/"])),
            ("gone", serde_json::json!(["http://forge.example/team"])),
            ("gone", serde_json::json!(["forge.example/team"])),
            ("gone_links", serde_json::json!(["https://forge.example/"])),
            ("gone_links", serde_json::json!(["new.example"])),
            ("gone", serde_json::json!(["ch"])),
            ("gone", serde_json::json!(["new.example"])),
            ("version", serde_json::json!("latest")),
            ("size", serde_json::json!(0)),
            ("size", serde_json::json!(300 * 1024 * 1024)),
            ("sha256", serde_json::json!("abc")),
            ("hosts", serde_json::json!([])),
            ("hosts", serde_json::json!(vec![NEW; 9])),
        ] {
            assert!(with(key, value.clone()).is_err(), "{key} {value}");
        }
        for address in [
            "http://new.example/mandy.zip",
            "https://new.example:8443/mandy.zip",
            "https://user@new.example/mandy.zip",
            "https://192.168.1.10/mandy.zip",
            "https://localhost/mandy.zip",
            "https://new.example/mandy.zip?x=1",
            "https://new.example/../mandy.zip",
            "https://new.example/./mandy.zip",
            "https://new.example/a%2fb.zip",
            "https://NEW.example/mandy.zip",
            "https://xn--mndy-5na.example/mandy.zip",
            "https://new.example/mandy.exe",
            "https://new.example",
        ] {
            assert!(with("hosts", serde_json::json!([address])).is_err(), "{address}");
        }
        assert!(with("books", serde_json::json!(["https://new.example/where"])).is_err());
    }

    /// A launch: the places are read, two agree, the book is kept; the places it adds are read at the next one, and count.
    #[test]
    fn a_book_agreed_on_is_kept_and_adds_places() {
        let base = tempfile::tempdir().unwrap();
        let answers = std::sync::Mutex::new(std::collections::HashMap::<String, Vec<u8>>::new());
        let put = |at: &str, book: &Book| {
            answers.lock().unwrap().insert(format!("{at}{FILE}"), serde_json::to_vec(book).unwrap());
        };
        let fetch = |url: &str| Ok(answers.lock().unwrap().get(url).cloned());
        let read = |hidden: &[&str]| current_with(base.path(), &also(hidden), &|_| {}, &fetch);
        // No book anywhere, as on the day of the release.
        assert!(read(&[]).book().is_none());
        assert_eq!(read(&[]).shown(), ["git.forge.example/Mandy/Mandy", "github.com/sample-team/mandy"]);

        // The two places of the repository are one voice: another place has to say it too.
        let first = Book { books: vec![TWO.into(), THREE.into()], ..book(7, "2.3.0", "zip", &[NEW]) };
        put(FORGE, &first);
        put(GITHUB, &first);
        assert!(read(&[ONE]).book().is_none());
        put(ONE, &first);
        assert!(read(&[]).book().is_none());
        assert_eq!(read(&[ONE]).book(), Some(&first));
        // The places it adds count from the next launch on, even for a launcher built without the other list.
        assert_eq!(spots(&[], &last(base.path())), also(&[FORGE, GITHUB, TWO, THREE]));
        let next = Book { books: first.books.clone(), ..book(8, "2.4.0", "next", &[NEW]) };
        put(TWO, &next);
        assert_eq!(read(&[]).book().unwrap().version, "2.3.0");
        put(THREE, &next);
        let known = read(&[]);
        assert_eq!((known.book().unwrap().version.as_str(), known.fresh), ("2.4.0", true));
        assert_eq!(known.shown(), ["new.example"]);
        // Nobody answers any more: the last one stays.
        answers.lock().unwrap().clear();
        let known = read(&[]);
        assert_eq!((known.book(), known.fresh), (Some(&next), false));
        assert_eq!(last(base.path()).book(), Some(&next));
    }

    /// Each place has a name of its own for the file, and what is there is scrambled. The old file still counts where the
    /// new one is not, and they agree with each other; a new place comes with the whole address of its file.
    #[test]
    fn a_book_is_read_under_the_name_it_has_at_each_place() {
        const FURTHER: &str = "https://further.example/notes/a81.dat";
        let base = tempfile::tempdir().unwrap();
        let answers = std::sync::Mutex::new(std::collections::HashMap::<String, Vec<u8>>::new());
        let asked = std::sync::Mutex::new(Vec::<String>::new());
        let put = |at: String, file: Vec<u8>| drop(answers.lock().unwrap().insert(at, file));
        let fetch = |url: &str| {
            asked.lock().unwrap().push(url.to_owned());
            Ok(answers.lock().unwrap().get(url).cloned())
        };
        let list = [Spot::folder(ONE, Some("palms.txt"), FILE), Spot::folder(TWO, Some("tide-4.bin"), FILE)];
        let read = || {
            asked.lock().unwrap().clear();
            current_with(base.path(), &list, &|_| {}, &fetch)
        };
        let hidden = |book: &Book, drawn: u8| scrambled(&serde_json::to_vec(book).unwrap(), [drawn; 8]);

        let first = Book { files: vec![FURTHER.into()], ..book(7, "2.3.0", "zip", &[NEW]) };
        put(format!("{ONE}palms.txt"), hidden(&first, 1));
        assert!(read().book().is_none(), "one place alone");
        // The other one still has the old file, for the older launchers.
        put(format!("{TWO}{FILE}"), serde_json::to_vec(&first).unwrap());
        let known = read();
        assert_eq!((known.book(), known.fresh), (Some(&first), true));
        let of_one: Vec<String> = asked.lock().unwrap().iter().filter(|url| url.starts_with(ONE)).cloned().collect();
        assert_eq!(of_one, [format!("{ONE}palms.txt")], "its old name is not asked for: the new file is there");
        // The new place counts from the next launch on, under its own name alone.
        let next = Book { files: first.files.clone(), ..book(8, "2.4.0", "next", &[NEW]) };
        put(FURTHER.into(), hidden(&next, 2));
        put(format!("{TWO}tide-4.bin"), hidden(&next, 3));
        assert_eq!(read().book(), Some(&next));
        let of_further: Vec<String> = asked.lock().unwrap().iter().filter(|url| url.contains("further")).cloned().collect();
        assert_eq!(of_further, [FURTHER]);
        // A file that is there and says nothing good is that place's answer: the old name does not stand in for it.
        put(format!("{TWO}tide-4.bin"), b"00".to_vec());
        put(format!("{TWO}{FILE}"), serde_json::to_vec(&book(9, "2.5.0", "last", &[NEW])).unwrap());
        assert_eq!(read().book(), Some(&next));
        assert!(!asked.lock().unwrap().contains(&format!("{TWO}{FILE}")));
        // The launchers up to 2.2.0 take folders alone in `books`, and leave a field they do not know aside.
        let as_folder = Book { books: vec![FURTHER.into()], ..first.clone() };
        assert!(Book::read(&serde_json::to_vec(&as_folder).unwrap()).is_err());
        assert!(Book::read(&serde_json::to_vec(&Book { files: vec![ONE.into()], ..first }).unwrap()).is_err());
    }

    /// Two others say that the forge is gone: its own voice does not count for it, nor that of what it writes to.
    #[test]
    fn a_host_is_gone_when_two_others_say_so() {
        let gone = |hosts: &[&str]| Book { gone: names(hosts), ..book(8, "2.3.0", "zip", &[NEW]) };
        let (forge, github) = (gone(&["forge.example"]), gone(&["github.com"]));
        assert_eq!(say(&[(ONE, &forge), (TWO, &forge)]), Some(forge.clone()));
        // One alone, whoever says it too for the forge.
        assert_eq!(say(&[(ONE, &forge)]), None);
        assert_eq!(say(&[(ONE, &forge), (GITHUB, &forge), (FORGE, &forge)]), None);
        // The forge once gone, GitHub speaks for itself.
        assert_eq!(say_after(&["forge.example"], &[(ONE, &forge), (GITHUB, &forge)]), Some(forge));
        // GitHub gone: the forge can say it, GitHub cannot.
        assert_eq!(say(&[(ONE, &github), (FORGE, &github)]), Some(github.clone()));
        assert_eq!(say(&[(ONE, &github), (GITHUB, &github)]), None);
        // One place cannot say that another is gone either.
        let of_one = gone(&["files.one.example"]);
        assert_eq!(say(&[(ONE, &of_one), (TWO, &of_one)]), None);
        assert_eq!(say(&[(THREE, &of_one), (TWO, &of_one)]), Some(of_one));
    }

    #[test]
    fn a_host_gone_takes_what_is_under_it_and_nothing_else() {
        let is_gone = |address: &str, gone: &[&str]| place::is_gone(address, &names(gone));
        for address in [FORGE, "https://forge.example", "https://forge.example/x", "https://git.forge.example"] {
            assert!(is_gone(address, &["forge.example"]) && !is_gone(address, &["github.com"]), "{address}");
        }
        assert!(is_gone(FORGE, &["git.forge.example"]) && !is_gone("https://forge.example/", &["git.forge.example"]));
        for address in [GITHUB, "https://github.com/sample-team/mandy", "https://api.github.com/repos/x", "https://sample-team.github.io/"] {
            assert!(is_gone(address, &["github.com"]) && !is_gone(address, &["forge.example"]), "{address}");
        }
        assert!(!is_gone("https://notforge.example/", &["forge.example"]));
        assert!(!is_gone("https://forge.example.evil.example/", &["forge.example"]));
    }

    /// An account lost takes what is its own, and the rest of the site stays.
    #[test]
    fn a_link_gone_takes_itself_and_leaves_the_site() {
        let is_gone = |address: &str, gone: &str| place::is_gone(address, &names(&[gone]));
        for link in ["https://hub.example/lost", "https://hub.example/lost/", "https://hub.example/Lost"] {
            for address in ["https://hub.example/lost", "https://hub.example/lost/", "https://hub.example/LOST/book/raw/branch/main/", "https://hub.example/api/v1/repos/lost/book/releases/latest"] {
                assert!(is_gone(address, link), "{address} {link}");
            }
            for address in ["https://hub.example/", "https://hub.example/lost-2/book", "https://hub.example/Mandy/Mandy", "https://git.hub.example/lost"] {
                assert!(!is_gone(address, link), "{address} {link}");
            }
        }
        // GitHub's other names for the same repository, and for nothing else of that team.
        for address in [
            "https://github.com/sample-team/lost/releases",
            "https://raw.githubusercontent.com/sample-team/lost/news/",
            "https://api.github.com/repos/sample-team/lost",
            "https://cdn.jsdelivr.net/gh/sample-team/lost@news/",
            "https://sample-team.github.io/lost/",
        ] {
            assert!(is_gone(address, "https://github.com/sample-team/lost") && is_gone(address, "https://github.com/sample-team"), "{address}");
            assert!(!is_gone(&address.replace("lost", "mandy"), "https://github.com/sample-team/lost"), "{address}");
        }
        assert!(!is_gone(GITHUB, "https://github.com/sample"));
    }

    /// The same book for the launchers before, which ban the site, and for this one, which bans the account and downloads from
    /// the rest of that site.
    #[test]
    fn a_book_bans_a_site_for_the_launchers_before_and_an_account_from_now_on() {
        const ZIP: &str = "https://hub.example/Mandy/Mandy/releases/download/v2.3.0/mandy-win64.zip";
        let base = tempfile::tempdir().unwrap();
        let of = Book { gone: names(&["hub.example"]), gone_links: Some(names(&["https://hub.example/lost"])), ..book(8, "2.3.0", "zip", &[NEW, ZIP]) };
        let file = serde_json::to_vec(&of).unwrap();
        let lines = std::cell::RefCell::new(Vec::new());
        let lost = also(&["https://hub.example/lost/book/", ONE, TWO]);
        let read = || current_with(base.path(), &lost, &|line| lines.borrow_mut().push(line.to_owned()), &|_| Ok(Some(file.clone())));
        let known = read();
        assert_eq!((known.fresh, known.downloads()), (true, names(&[NEW, ZIP])));
        assert!(known.is_gone("https://hub.example/lost/book/") && !known.is_gone("https://hub.example/Mandy/Mandy"));
        // Kept as it is, and the lost place is not read any more.
        assert_eq!(last(base.path()).gone(), names(&["https://hub.example/lost"]));
        assert!(!spots(&lost, &last(base.path())).iter().any(|spot| spot.at.contains("lost")));
        let log = lines.borrow().join("\n");
        assert!(log.contains("no longer at an account of hub.example") && !log.contains("example/lost"), "{log}");
        // None at all: the site is banned for the others alone.
        let none = Book { gone_links: Some(vec![]), ..of };
        assert!(Book::read(&serde_json::to_vec(&none).unwrap()).unwrap().gone.is_empty());
    }

    /// The forge taken over, launch after launch: it lies, two others say it is gone, it is not read any more, not even
    /// without a network; then a later book takes it back.
    #[test]
    fn a_forge_taken_over_is_left_then_taken_back() {
        let base = tempfile::tempdir().unwrap();
        let answers = std::sync::Mutex::new(std::collections::HashMap::<String, Vec<u8>>::new());
        let asked = std::sync::Mutex::new(Vec::<String>::new());
        let put = |at: &str, book: &Book| {
            answers.lock().unwrap().insert(format!("{at}{FILE}"), serde_json::to_vec(book).unwrap());
        };
        let fetch = |url: &str| {
            asked.lock().unwrap().push(url.to_owned());
            Ok(answers.lock().unwrap().get(url).cloned())
        };
        let lines = std::cell::RefCell::new(Vec::new());
        let read = || {
            asked.lock().unwrap().clear();
            current_with(base.path(), &also(&[ONE, TWO]), &|line| lines.borrow_mut().push(line.to_owned()), &fetch)
        };
        let forge_asked = || asked.lock().unwrap().iter().any(|url| url.starts_with(FORGE));

        let good = book(7, "2.3.0", "zip", &[NEW]);
        [FORGE, GITHUB, ONE, TWO].iter().for_each(|at| put(at, &good));
        assert_eq!(read().book(), Some(&good));
        // Taken over: it lies, and one place alone says that it is gone. Nothing changes.
        put(FORGE, &book(99, "9.9.9", "evil", &[EVIL]));
        let left = Book { gone: names(&["forge.example"]), ..book(8, "2.3.0", "zip", &[NEW]) };
        put(ONE, &left);
        let known = read();
        assert!(!known.is_gone(FORGE) && known.book() == Some(&good) && forge_asked());
        // The second one says it: at once, without the forge's word.
        put(TWO, &left);
        let known = read();
        assert!(known.is_gone(FORGE) && !known.is_gone(GITHUB) && known.fresh);
        assert_eq!((known.shown(), known.repositories()), (names(&["new.example"]), names(&["https://github.com/sample-team/mandy"])));
        assert!(lines.borrow().iter().any(|line| line == "Where Mandy is: no longer at forge.example"));

        // The next start, without any network: known before anybody is asked, and the forge is not.
        let kept = std::mem::take(&mut *answers.lock().unwrap());
        assert!(last(base.path()).is_gone(FORGE) && !addresses(base.path(), "x").iter().any(|url| url.starts_with(FORGE)));
        assert!(read().is_gone(FORGE) && !forge_asked());
        *answers.lock().unwrap() = kept;

        // Back in Mandy's hands: a later book does not name it any more, and it is read again after that.
        let back = book(9, "2.3.0", "zip", &[NEW]);
        put(GITHUB, &back);
        put(ONE, &back);
        assert!(!read().is_gone(FORGE) && !forge_asked());
        read();
        assert!(forge_asked());
    }

    /// Fewer than two voices left, nobody could ever say anything again: refused, and said. Those who say it stay, unless
    /// the book also drops a place that only the last one gave.
    #[test]
    fn a_book_that_would_leave_nobody_to_agree_is_refused() {
        let base = tempfile::tempdir().unwrap();
        let before = Book { books: vec![THREE.into()], ..book(7, "2.3.0", "zip", &[NEW]) };
        let after = Book { gone: names(&["forge.example", "github.com"]), ..book(8, "2.3.0", "zip", &[NEW]) };
        let kept = Book { books: before.books.clone(), ..after.clone() };
        for (book, taken) in [(&after, false), (&kept, true)] {
            keep(base.path(), &Known { book: Some(before.clone()), ..Known::default() }).unwrap();
            let lines = std::cell::RefCell::new(Vec::new());
            let said = serde_json::to_vec(book).unwrap();
            let fetch = |url: &str| Ok((url.starts_with(ONE) || url.starts_with(THREE)).then(|| said.clone()));
            let known = current_with(base.path(), &also(&[ONE]), &|line| lines.borrow_mut().push(line.to_owned()), &fetch);
            assert_eq!((known.is_gone(FORGE), known.fresh, last(base.path()).is_gone(FORGE)), (taken, taken, taken));
            let refused = lines.borrow().iter().any(|line| line.contains("leaves fewer than 2 places able to agree is refused"));
            assert_eq!(refused, !taken);
        }
    }

    /// A place that is not in the repository is never named in the log, not even by an error that has its address.
    #[test]
    fn the_log_does_not_name_the_other_places() {
        let base = tempfile::tempdir().unwrap();
        let lines = std::cell::RefCell::new(Vec::new());
        let good = serde_json::to_vec(&book(7, "2.3.0", "zip", &[NEW])).unwrap();
        for answer in [Ok(Some(good)), Ok(Some(b"{}".to_vec())), Err(())] {
            current_with(base.path(), &also(&[ONE]), &|line| lines.borrow_mut().push(line.to_owned()), &|url| match &answer {
                Ok(bytes) => Ok(bytes.clone()),
                Err(()) => Err(anyhow::anyhow!("cannot reach {url}")),
            });
        }
        let log = lines.into_inner().join("\n");
        assert!(log.contains("another place: book 7, v2.3.0") && log.contains("another place: no answer"), "{log}");
        assert!(log.contains("git.forge.example") && !log.contains("one.example"), "{log}");
    }

    /// The list `build.rs` reads, line by line, and what it writes into the program.
    #[test]
    fn the_list_of_places_is_checked() {
        let listed = |folder: &str, voice: Option<&str>, releases: Option<&str>| Listed {
            folder: folder.to_owned(),
            book: None,
            message: None,
            voice: voice.map(str::to_owned),
            releases: releases.map(str::to_owned),
        };
        const REPOSITORY: &str = "https://git.forge.example/Mandy/Mandy";
        let text = format!(
            "\u{feff}# ours\r\n\r\n{FORGE}  voice=forge  releases={REPOSITORY}   # the forge\r\n{GITHUB}\tvoice=forge\n  {ONE}\n\
             link https://forge.example/\nrelay https://relay.example/ # the count\n"
        );
        let list = List::read(&text).unwrap();
        let places = [listed(FORGE, Some("forge"), Some(REPOSITORY)), listed(GITHUB, Some("forge"), None), listed(ONE, None, None)];
        assert_eq!((list.places.as_slice(), list.links.as_slice()), (places.as_slice(), names(&["https://forge.example/"]).as_slice()));
        assert_eq!(list.voices(), 2);
        assert_eq!(list.relay.as_deref(), Some("https://relay.example/"));
        assert!(list.code().ends_with(r#", relay: Some("https://relay.example/"), keys: &[] }"#), "{}", list.code());
        assert!(list.code().contains(&format!("folder: \"{ONE}\", book: None, message: None, voice: None, releases: None")));
        // The names of the two files, the same at the places of one voice.
        let named = format!("{FORGE} voice=forge book=a.dat message=b.dat\n{GITHUB} voice=forge book=a.dat\n{ONE} book=c.dat\n");
        let named = List::read(&named).unwrap();
        assert_eq!((named.places[0].book.as_deref(), named.places[0].message.as_deref()), (Some("a.dat"), Some("b.dat")));
        assert!(named.code().contains(&format!("folder: \"{ONE}\", book: Some(\"c.dat\"), message: None")));
        let twice = List::read(&format!("{ONE} book=a.dat\n{TWO} message=a.dat\n")).unwrap_err();
        assert!(twice.starts_with("line 2: ") && twice.contains("gives the other away"), "{twice}");
        assert_eq!(List::read("# none\n").unwrap(), List::default());
        assert_eq!(List::default().code(), "crate::place::Program { places: &[], links: &[], relay: None, keys: &[] }");

        for (line, why) in [
            ("http://three.example/", "address of a folder"),
            ("https://three.example/where-is-mandy.json", "address of a folder"),
            ("https://three.example:8443/", "address of a folder"),
            ("https://three.example/ https://two.example/", "only voice="),
            ("https://three.example/ voice=a voice=b", "only voice="),
            ("https://three.example/ voice=La.Forge", "small letters"),
            ("https://three.example/ book=where-is-Mandy.json", "searched for"),
            ("https://three.example/ book=a/b.dat", "name of a file"),
            ("https://three.example/ book=a.dat book=b.dat", "name of a file"),
            ("https://three.example/ message=", "name of a file"),
            ("https://three.example/ book=a.dat message=a.dat", "the same name"),
            ("https://three.example/ releases=https://three.example/mandy", "repository"),
            ("https://three.example/ releases=https://three.example/team/mandy/", "repository"),
            ("https://three.example/ releases=https://three.example/team/mandy", "of the same kind"),
            ("https://other.one.example/", "the same site"),
            ("https://other.one.example/ voice=one", "the same site"),
            ("https://sample-team.github.io/mandy/", "the same site"),
            ("link https://three.example", "a link is"),
            ("link https://three.example/ https://two.example/", "a link is"),
            ("relay https://three.example/", "one relay"),
            ("relay http://three.example/", "one relay"),
            ("relay", "one relay"),
            ("key", "a key is"),
            ("key 00ff", "a key is"),
            (&format!("key {}", "AB".repeat(32)), "a key is"),
            (&format!("key {} more", "ab".repeat(32)), "a key is"),
        ] {
            let error = List::read(&format!("{text}{line}\n")).unwrap_err();
            assert!(error.starts_with("line 8: ") && error.contains(why), "{line}: {error}");
            assert!(!error.contains("example"), "{error}");
        }
    }

    /// The pages of Mandy: the program's, those of the repositories the book downloads from, none of a host that is gone.
    #[test]
    fn a_page_is_mandys_by_the_list_or_by_the_book() {
        const OF_BOOK: &str = "https://code.new.example/team/mandy/releases/download/v2.3.0/mandy-win64.zip";
        let none = Known::default();
        let moved = known("2.3.0", "", &[OF_BOOK], true);
        for url in ["https://forge.example", "https://forge.example/", "https://forge.example/news", "https://git.forge.example/Mandy/x"] {
            assert!(none.is_page(url) && moved.is_page(url), "{url}");
        }
        assert!(moved.is_page("https://code.new.example/team/mandy/releases/tag/v2.3.0"));
        assert!(!none.is_page("https://code.new.example/team/mandy") && !moved.is_page("https://code.new.example/else/x"));
        assert_eq!(moved.repositories()[0], "https://code.new.example/team/mandy");
        assert_eq!(moved.shown(), ["code.new.example/team/mandy"]);
        let gone = known_without(&["forge.example"], "2.3.0", "", &[OF_BOOK], true);
        assert!(!gone.is_page("https://forge.example/") && !gone.is_page("https://git.forge.example/Mandy/x"));
        assert!(gone.is_page("https://github.com/sample-team/mandy"));
    }

    /// The book to publish, read as the launcher reads it: the file MANDY_BOOK names (docs/where-is-mandy.md).
    #[test]
    #[ignore = "needs MANDY_BOOK, a where-is-mandy.json"]
    fn book_file_is_good() {
        let file = std::env::var("MANDY_BOOK").expect("set MANDY_BOOK to the file");
        let file = fs::read(file).unwrap();
        // And signed, when MANDY_BOOK_KEY has the public half of the key.
        let key = std::env::var("MANDY_BOOK_KEY").unwrap_or_default();
        let keys = [key.as_str()];
        let (book, seal) = read_file(if key.is_empty() { &[] } else { &keys }, &file).unwrap();
        println!("signed: {}, message: {}", seal.is_some(), book.message.is_some());
        println!("ok: book {}, v{}, {} hosts, {} books", book.seq, book.version, book.hosts.len(), book.books.len());
    }

    /// What a place answers: `book` signed with the made-up key `seed`, its plain fields being `plain`'s.
    fn signed_file(book: &Book, plain: &Book, seed: u8) -> Vec<u8> {
        let seal = sealed(&serde_json::to_string(book).unwrap(), seed);
        let mut file = serde_json::to_value(plain).unwrap();
        file.as_object_mut().unwrap().extend(serde_json::to_value(seal).unwrap().as_object().unwrap().clone());
        file.to_string().into_bytes()
    }

    /// A launcher that has a key, launch after launch: every place but one is somebody else's.
    #[test]
    fn with_a_key_only_what_is_signed_counts_however_many_say_otherwise() {
        let base = tempfile::tempdir().unwrap();
        let (ours, spare) = (key(1), key(2));
        let keys = [ours.as_str(), spare.as_str()];
        let answers = std::sync::Mutex::new(std::collections::HashMap::<String, Vec<u8>>::new());
        let put = |at: &str, file: Vec<u8>| drop(answers.lock().unwrap().insert(format!("{at}{FILE}"), file));
        let fetch = |url: &str| Ok(answers.lock().unwrap().get(url).cloned());
        let read = || current_of(&keys, base.path(), &also(&[ONE, TWO]), &|_| {}, &fetch);
        let every = |file: &[u8]| [FORGE, GITHUB, ONE, TWO].iter().for_each(|at| put(at, file.to_vec()));

        // A book that two places made an older launcher keep, out of reach of any other: it is not kept on.
        let evil = book(u64::MAX, "9.9.9", "evil", &[EVIL]);
        keep(base.path(), &Known { book: Some(evil.clone()), ..Known::default() }).unwrap();
        assert!(last(base.path()).book().is_some() && last_of(&keys, base.path()).book().is_none());
        // Every place says it, unsigned, then signed by somebody else, then with the signature of another book of ours.
        let good = book(7, "2.3.0", "zip", &[NEW]);
        let mut borrowed: serde_json::Value = serde_json::from_slice(&signed_file(&good, &good, 1)).unwrap();
        borrowed["signed"] = serde_json::to_string(&evil).unwrap().into();
        for file in [serde_json::to_vec(&evil).unwrap(), signed_file(&evil, &evil, 3), borrowed.to_string().into_bytes()] {
            every(&file);
            let known = read();
            assert!(known.book().is_none() && !known.fresh && known.signed_only && known.downloads().is_empty());
        }

        // One place alone has the signed one: it is heard, and the fields beside what is signed are not.
        put(TWO, signed_file(&good, &evil, 1));
        let known = read();
        assert_eq!((known.book(), known.fresh), (Some(&good), true));
        // Kept with its signature: it holds without a network, and not when the file is changed on this PC.
        assert_eq!(last_of(&keys, base.path()).book(), Some(&good));
        let kept = fs::read_to_string(base.path().join(FILE)).unwrap();
        fs::write(base.path().join(FILE), kept.replace("2.3.0", "9.9.9")).unwrap();
        assert!(last_of(&keys, base.path()).book().is_none());
        fs::write(base.path().join(FILE), kept).unwrap();

        // The one of the spare key counts as well, scrambled as it is at the places, and the last of two is taken.
        let next = book(8, "2.4.0", "next", &[NEW]);
        put(ONE, scrambled(&signed_file(&next, &next, 2), [5; 8]));
        assert_eq!(read().book(), Some(&next));
        // An old one of ours, said again everywhere, takes nobody back.
        every(&signed_file(&good, &good, 1));
        let known = read();
        assert_eq!((known.book(), known.fresh), (Some(&next), false));
        // A launcher without a key reads the fields as ever.
        let other = tempfile::tempdir().unwrap();
        assert_eq!(current_with(other.path(), &also(&[ONE, TWO]), &|_| {}, &fetch).book(), Some(&good));
    }

    /// Signed twice under one `seq`, by a mistake of publication.
    #[test]
    fn with_a_key_a_seq_signed_twice_does_not_undo_the_book_kept() {
        let ours = key(1);
        let old = book(7, "2.3.0", "zip", &[NEW]);
        let new = Book { message: Some(sha("now")), ..old.clone() };
        let said = std::sync::Mutex::new(String::new());
        let read = |base: &Path, first: Option<&Book>, second: Option<&Book>| {
            let fetch = |url: &str| {
                let book = if url.starts_with(FORGE) { first } else if url.starts_with(ONE) { second } else { None };
                Ok(book.map(|book| signed_file(book, book, 1)))
            };
            current_of(&[&ours], base, &also(&[ONE]), &|line| said.lock().unwrap().push_str(line), &fetch)
        };
        let base = tempfile::tempdir().unwrap();
        read(base.path(), Some(&new), None);
        // The old one alone, at a place that was not brought up to date.
        let known = read(base.path(), Some(&old), None);
        assert_eq!((known.book(), known.fresh), (Some(&new), false));
        assert!(said.lock().unwrap().contains("book 7 says something else than the one kept"));
        // The one kept is still somewhere, after the old one in the list.
        let known = read(base.path(), Some(&old), Some(&new));
        assert_eq!((known.book(), known.fresh), (Some(&new), true));
        assert_eq!(last_of(&[&ours], base.path()).book(), Some(&new));
        // Nothing kept: the first place of the list.
        let other = tempfile::tempdir().unwrap();
        assert_eq!(read(other.path(), Some(&old), Some(&new)).book(), Some(&old));
        // A higher `seq` is taken as ever.
        let next = Book { seq: 8, ..old.clone() };
        assert_eq!(read(base.path(), Some(&old), Some(&next)).book(), Some(&next));
    }

    /// Two readings at once: the one that ends last started before the other kept its book.
    #[test]
    fn with_a_key_a_reading_that_ends_last_does_not_undo_the_other() {
        let ours = key(1);
        let keys = [ours.as_str()];
        let old = book(7, "2.3.0", "zip", &[NEW]);
        let ban = Book { seq: 8, gone: vec!["evil.example".into()], ..old.clone() };
        let without = Book { seq: 8, ..old.clone() };
        let base = tempfile::tempdir().unwrap();
        // `then` runs while the place has not answered.
        let read = |book: &Book, then: &(dyn Fn() + Sync)| {
            let fetch = |url: &str| {
                Ok(url.starts_with(FORGE).then(|| {
                    then();
                    signed_file(book, book, 1)
                }))
            };
            current_of(&keys, base.path(), &[], &|_| {}, &fetch)
        };
        read(&old, &|| {});
        let known = read(&without, &|| drop(read(&ban, &|| {})));
        assert_eq!((known.book(), known.fresh), (Some(&ban), false));
        assert_eq!(last_of(&keys, base.path()).book(), Some(&ban));
    }

    /// One place left is enough for a signed book; none is not.
    #[test]
    fn a_signed_book_leaves_one_place_at_least() {
        let ours = key(1);
        let of = |gone: &[&str]| Book { gone: names(gone), ..book(8, "2.3.0", "zip", &[NEW]) };
        for (gone, taken) in [(&["forge.example", "github.com"][..], true), (&["forge.example", "github.com", "files.one.example"], false)] {
            let base = tempfile::tempdir().unwrap();
            let file = signed_file(&of(gone), &of(gone), 1);
            let known = current_of(&[&ours], base.path(), &also(&[ONE]), &|_| {}, &|_| Ok(Some(file.clone())));
            assert_eq!(known.fresh, taken, "{gone:?}");
        }
    }

    #[test]
    fn with_a_key_the_message_is_the_one_the_book_names() {
        let named = |message: Option<&str>| Book { message: message.map(sha), ..book(8, "2.3.0", "zip", &[NEW]) };
        let known = |message, signed_only| Known { book: Some(named(message)), signed_only, ..Known::default() };
        assert!(known(Some("text"), true).vouches_for(b"text"));
        assert!(!known(Some("text"), true).vouches_for(b"other") && !known(None, true).vouches_for(b"text"));
        assert!(!Known { signed_only: true, ..Known::default() }.vouches_for(b"text"));
        assert!(known(None, false).vouches_for(b"text"));
        let bad = serde_json::to_vec(&Book { message: Some("abc".into()), ..named(None) }).unwrap();
        assert!(Book::read(&bad).is_err());
    }

    /// The example of the documentation is a good one, but for its made-up addresses.
    #[test]
    fn the_example_is_a_good_book() {
        let example = include_bytes!("../../../docs/where-is-mandy.example.json");
        assert_eq!(Book::read(example).unwrap().seq, 1);
    }
}
