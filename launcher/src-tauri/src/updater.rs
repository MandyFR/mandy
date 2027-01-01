//! The launcher's updates. No address of Mandy is written here: the places it is published at come from the program's list
//! and from the address book (`address_book.rs`).
//!
//! 1. **The book decides.** When two voices agree on one now, its version, its SHA-256 and its hosts are the update, whatever
//!    the places of releases answer.
//! 2. The places of releases of the list, a forge and GitHub, are asked all the same, for the book somebody forgot: a version
//!    newer than the book's is taken when **both** have it with the same file. One of them alone never goes over a book,
//!    since a single name that was lost and taken again would be enough.
//! 3. Without an agreement now, they decide by themselves: a version is offered when every one that answers has it, with the
//!    same SHA-256 for mandy-win64.zip. The one that cannot be reached, refuses requests, or no longer has the repository
//!    is not waited for. The last book agreed on still holds for a version they do not go beyond.
//! 4. With nobody, the last book kept decides, if it is newer than this launcher; else there is no update.
//!
//! **A launcher that has a key (`seal.rs`) goes by the signed book alone**, 2 and 3 are not for it: the places of releases
//! are where its file is taken from, and what they announce by themselves is not offered.
//!
//! Never a version older than this launcher's. A host that a book says is no longer Mandy's has no part in any of it.
//! Wherever the zip comes from, it is kept only with the SHA-256 decided on. The standalone install (`selfinstall.rs`)
//! follows the same rules, and so does a zip the player has ([`look_at_zip`]). launcher.log says which way was taken.

use std::{
    cmp::Ordering,
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tempfile::NamedTempFile;
use zip::ZipArchive;

#[cfg(windows)]
use crate::process;
use crate::{
    address_book::{self, Known},
    config::Config,
    place::{self, host as host_of, plain_name},
    replace,
    selfinstall::{self, GAME_RUNTIME, LAUNCHER_EXE},
};

#[cfg(any(target_os = "linux", test))]
pub(crate) mod linux_launcher;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "its tests run everywhere"))]
pub(crate) mod mac_app;

/// The two kinds of places that publish releases; the program's list has one of each at most, or none. Every address asked
/// is made here, from the version: none is read from a host's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Host {
    /// Mandy's own forge (Forgejo): asked first.
    Forge,
    GitHub,
}

impl Host {
    pub(crate) const BOTH: [Host; 2] = [Host::Forge, Host::GitHub];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Host::Forge => self.repository().and_then(host_of).unwrap_or("the forge"),
            Host::GitHub => "GitHub",
        }
    }

    /// Mandy's repository there, if the list has one.
    pub(crate) fn repository(self) -> Option<&'static str> {
        address_book::repository(self == Host::GitHub)
    }

    /// Its host, and the repository on it (`team/repository`).
    fn parts(self) -> Option<(&'static str, &'static str)> {
        self.repository()?.strip_prefix("https://")?.split_once('/')
    }

    /// The description of its latest release (the same fields on both).
    pub(crate) fn latest_api(self) -> Option<String> {
        let (host, repository) = self.parts()?;
        Some(match self {
            Host::Forge => format!("https://{host}/api/v1/repos/{repository}/releases/latest"),
            Host::GitHub => format!("https://api.github.com/repos/{repository}/releases/latest"),
        })
    }

    /// A file of the release of `version`, found by its tag (`v2.0.0`). Asked only of a host of the list.
    pub(crate) fn file(self, version: &str, name: &str) -> String {
        format!("{}/releases/download/v{}/{name}", self.repository().unwrap_or_default(), name_of(version))
    }

    /// The host `url` is an address of, among the only ones opened.
    pub(crate) fn of(url: &str) -> Option<Self> {
        Self::BOTH.into_iter().find(|host| host.allows(url))
    }

    /// The only addresses opened, over https, the exact host name (no port number, no user part). On the forge, the
    /// description of the latest release and a release's zip, Linux launcher, Mac's installer, driver for a BC-250 and checksums. On GitHub, Mandy's repository: its releases
    /// in the API, its release downloads and its latest release; the two hosts GitHub's downloads redirect to are taken
    /// whole (their paths are signed and change).
    fn allows(self, url: &str) -> bool {
        let (Some(home), Some((_, repository))) = (self.repository(), self.parts()) else { return false };
        if self == Host::Forge {
            return Some(url) == self.latest_api().as_deref()
                || url
                    .strip_prefix(home)
                    .and_then(|rest| rest.strip_prefix("/releases/download/"))
                    .and_then(|rest| rest.split_once('/'))
                    .is_some_and(|(tag, file)| plain_name(tag) && [ASSET_NAME, LINUX_NAME, MAC_NAME, BC250_NAME, CHECKSUMS_NAME].contains(&file));
        }
        let Some((host, path)) = https_parts(url) else { return false };
        let releases = |start: &str| path.strip_prefix(start)?.strip_prefix(repository)?.strip_prefix("/releases/");
        match host {
            "api.github.com" => plain_path(path) && releases("/repos/").is_some(),
            "github.com" => {
                plain_path(path)
                    && releases("/")
                        .is_some_and(|rest| rest.starts_with("download/") || rest == "latest" || rest.starts_with("latest/"))
            }
            "objects.githubusercontent.com" | "release-assets.githubusercontent.com" => true,
            _ => false,
        }
    }
}

/// The page of the release of `version` in a repository.
pub(crate) fn release_page(repository: &str, version: &str) -> String {
    format!("{repository}/releases/tag/v{}", name_of(version))
}

/// What the release in `zip`, whose SHA-256 was checked, says of the file `name` in its line of [`CHECKSUMS_NAME`]'s kind (`entry`). None: nothing.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn sum_in(zip: File, entry: &str, name: &str) -> Result<Option<String>> {
    let mut archive = ZipArchive::new(zip).context("Opening the release")?;
    let Ok(member) = archive.by_name(entry) else { return Ok(None) };
    let mut text = String::new();
    member.take(4096).read_to_string(&mut text).with_context(|| format!("Reading {entry} of the release"))?;
    Ok(parse_checksum(&text, name))
}

/// The file `name` of the release in `offer`: beside its zip at each of its sources.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn beside(offer: &Offer, name: &'static str, sha256: String) -> Offer {
    let beside = |source: &Source| match source {
        Source::Host(host) => Some(Source::Host(*host)),
        Source::Address(address) => address.strip_suffix(ASSET_NAME).map(|folder| Source::Address(format!("{folder}{name}"))),
    };
    Offer { file: name, sha256, sources: offer.sources.iter().filter_map(beside).collect(), size: None, ..offer.clone() }
}

/// How slow the first host's download of the zip may be before it is given up for the other's: fewer than `min_bytes` in
/// `window` (no answer at all included). The second host keeps the client's own timeouts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stall {
    pub window: Duration,
    pub min_bytes: u64,
}

/// The first host is given up under about 100 KB/s held for 20 s.
pub(crate) const FIRST_HOST_STALL: Stall = Stall { window: Duration::from_secs(20), min_bytes: 20 * 100 * 1024 };

/// The connection to the first host for the zip: given up after this (the second one keeps the client's 15 s).
const FIRST_HOST_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub const ASSET_NAME: &str = "mandy-win64.zip";
/// The same release for Linux, with its launcher (`updater/linux_launcher.rs`).
pub const LINUX_NAME: &str = "mandy-linux64.tar.gz";
/// The same release for a Mac: the installer with the app (`updater/mac_app.rs`).
pub const MAC_NAME: &str = "Mandy.pkg";
/// The driver Linux's launcher offers on an ASRock BC-250 (bc250.rs), beside them.
pub const BC250_NAME: &str = "bc250-directmesh-1.4.tar.gz";
pub const CHECKSUMS_NAME: &str = "SHA256SUMS.txt";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

pub(crate) const MAX_RELEASE_ZIP: u64 = 256 * 1024 * 1024;
const MAX_RELEASE_MEMBER: u64 = 128 * 1024 * 1024;

/// What the window is told of an update. Nothing is installed from it: see [`Offer`].
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_name: String,
    pub release_url: String,
    pub notes: String,
    pub asset_size: Option<u64>,
    /// After an install that leaves this launcher open (Linux): the game's runtime that is there now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub stage: String,
    pub message: String,
    pub bytes: u64,
    pub total: Option<u64>,
    /// The standalone launcher's own release was not found: the latest one is installed instead (`selfinstall.rs`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Fallback>,
}

/// The version a standalone launcher asked for, and the latest release it installs instead.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fallback {
    pub wanted: String,
    pub latest: String,
}

/// An answer that says the release (or file) is not there: HTTP 404, 410, or 451 for a repository taken down. Told apart
/// from a connection that fails.
#[derive(Debug)]
pub(crate) struct NotFound(pub(crate) String);

impl std::fmt::Display for NotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} is not there", self.0)
    }
}

impl std::error::Error for NotFound {}

/// The error, or one it was made from, is a [`NotFound`].
pub(crate) fn is_not_found(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| cause.is::<NotFound>())
}

/// The host could not be reached: the connection failed or timed out, or it answered HTTP 5xx. An HTTP 404
/// ([`NotFound`]) is not this.
#[derive(Debug)]
pub(crate) struct Unreachable(pub(crate) String);

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} cannot be reached", self.0)
    }
}

impl std::error::Error for Unreachable {}

/// The error, or one it was made from, says the host could not be reached: an [`Unreachable`] (a connection that failed
/// or timed out, an HTTP 5xx), or an answer cut while it was read (a timeout in the middle of the body).
pub(crate) fn is_unreachable(error: &anyhow::Error) -> bool {
    // An `Unreachable` given as context is found by `downcast_ref` (it walks the context layers), one made as the
    // error itself by the chain.
    !is_not_found(error)
        && (error.downcast_ref::<Unreachable>().is_some()
            || error.chain().any(|cause| cause.is::<Unreachable>() || cause.is::<std::io::Error>()))
}

/// The host takes no more requests from this address for now: an HTTP 403 or 429. GitHub's API, asked without a token,
/// answers 60 requests an hour per address (shared by everyone behind it).
#[derive(Debug)]
pub(crate) struct RateLimited(pub(crate) String);

impl std::fmt::Display for RateLimited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} refuses requests for now", self.0)
    }
}

impl std::error::Error for RateLimited {}

pub(crate) fn is_rate_limited(error: &anyhow::Error) -> bool {
    error.downcast_ref::<RateLimited>().is_some() || error.chain().any(|cause| cause.is::<RateLimited>())
}

/// Why there is no release to offer or install, when it is not a failure of this PC. The code in brackets starts the
/// error's text: the front end shows its own sentence for it, in the player's language (`releaseError.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoRelease {
    /// Neither host answers.
    Unreachable,
    /// The forge does not answer, and GitHub refuses requests for now.
    RateLimited,
    /// Each host has another mandy-win64.zip for the same version.
    FilesDiffer,
    /// The version a standalone launcher installs is not on both hosts, nor is a newer one.
    NotAvailable,
    /// The launcher was built without a list of places: it knows no address of Mandy.
    NoPlaces,
}

impl NoRelease {
    const fn code(self) -> &'static str {
        match self {
            NoRelease::Unreachable => "unreachable",
            NoRelease::RateLimited => "rate-limited",
            NoRelease::FilesDiffer => "files-differ",
            NoRelease::NotAvailable => "not-available",
            NoRelease::NoPlaces => "no-places",
        }
    }
}

impl std::fmt::Display for NoRelease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            NoRelease::Unreachable => "No place where Mandy is published can be reached. Check your connection and try again later",
            NoRelease::RateLimited => {
                "The forge cannot be reached, and GitHub takes no more requests from this connection for now. Try again later"
            }
            NoRelease::FilesDiffer => "The places where Mandy is published do not have the same file for this version: nothing is installed",
            NoRelease::NotAvailable => "This version of Mandy cannot be downloaded for now. Try again later",
            NoRelease::NoPlaces => "This launcher was built without the addresses of Mandy: it cannot look for updates",
        };
        write!(f, "[{}] {text}", self.code())
    }
}

/// A host's API gives `null` for a release without a title or notes.
fn null_as_empty<'de, D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

/// A release as the API of either host describes it.
#[derive(Deserialize)]
struct ReleaseJson {
    tag_name: String,
    #[serde(default, deserialize_with = "null_as_empty")]
    name: String,
    #[serde(default, deserialize_with = "null_as_empty")]
    body: String,
    #[serde(default)]
    assets: Vec<AssetJson>,
}

#[derive(Deserialize)]
struct AssetJson {
    name: String,
    #[serde(default)]
    size: u64,
    /// GitHub's own SHA-256 of the file (`sha256:…`); the forge gives none.
    #[serde(default)]
    digest: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: String,
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.pre.cmp(&other.pre),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_semver(raw: &str) -> Option<SemVer> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let (core, pre) = match stripped.split_once('-') {
        Some((c, p)) => (c, p.to_owned()),
        None => (stripped, String::new()),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

/// Whether `text` is a version as Mandy's releases have them: three numbers.
pub(crate) fn is_version(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    parts.len() == 3 && parts.iter().all(|part| (1..=4).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()))
}

/// A small repair of a version has its name and a letter, `2.2.6b`, then `2.2.6c`. The launchers up to 2.2.5 know three
/// numbers and nothing else, and would find no update at all where a letter is: so its number everywhere (the exe, the
/// address book, what is noted) is `2.2.602`, a hundred times the last one and the letter's place in the alphabet, which
/// is newer than theirs to them too. Players and the releases' tags have the name ([`name_of`]). (The page has the same
/// rule: `lib/version.ts`.)
fn letter_of(version: &str) -> Option<(&str, u64, char)> {
    let (front, last) = version.rsplit_once('.').filter(|_| is_version(version))?;
    let last: u64 = last.parse().ok()?;
    let letter = u8::try_from(last % 100).ok().filter(|at| (2..=26).contains(at))?;
    (last >= 100).then(|| (front, last / 100, char::from(b'a' + letter - 1)))
}

/// How a version of Mandy is written for players and in the tag of its release: `2.2.602` is `2.2.6b`, any other as it is.
pub(crate) fn name_of(version: &str) -> String {
    letter_of(version).map_or_else(|| version.to_owned(), |(front, last, letter)| format!("{front}.{last}{letter}"))
}

/// The number of the version of that name, as [`name_of`] writes it; none for what is no version of Mandy.
pub(crate) fn number_of(name: &str) -> Option<String> {
    let number = match name.as_bytes().last() {
        Some(letter @ b'b'..=b'z') => {
            let (front, last) = name[..name.len() - 1].rsplit_once('.')?;
            let last: u64 = last.parse().ok().filter(|last| (1..=99).contains(last))?;
            format!("{front}.{}", last * 100 + u64::from(letter - b'a' + 1))
        }
        _ => name.to_owned(),
    };
    (is_version(&number) && name_of(&number) == name).then_some(number)
}

/// Where a version of Mandy is among the others: one with a letter comes behind the one without, and before the next.
fn rank(version: &str) -> Option<SemVer> {
    let mut rank = parse_semver(version)?;
    rank.patch = match letter_of(version.trim()) {
        Some(_) => rank.patch,
        None => rank.patch.checked_mul(100)?,
    };
    Some(rank)
}

/// Whether `latest` is a newer version of Mandy than `current`.
pub fn is_newer(current: &str, latest: &str) -> bool {
    rank(current).zip(rank(latest)).is_some_and(|(current, latest)| current < latest)
}

/// How two versions of anything else compare (a mod's), when both are versions.
pub(crate) fn compare_versions(current: &str, latest: &str) -> Option<Ordering> {
    Some(parse_semver(current)?.cmp(&parse_semver(latest)?))
}

/// A SHA-256 as text, in lower case.
pub(crate) fn sha256_of(text: &str) -> Option<String> {
    (text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())).then(|| text.to_ascii_lowercase())
}

fn parse_checksum(contents: &str, filename: &str) -> Option<String> {
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next().unwrap_or("").trim_start_matches('*');
        if let Some(hash) = sha256_of(hash)
            && (name.eq_ignore_ascii_case(filename)
                || Path::new(name)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(filename)))
        {
            return Some(hash);
        }
    }
    None
}

/// The host and the path (without query or fragment) of an https address.
fn https_parts(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = match rest.find(['/', '?', '#']) {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, ""),
    };
    Some((host, path.split(['?', '#']).next().unwrap_or("")))
}

/// No way out of the folder a path starts in: no dot segment, no encoded dot or slash, no backslash.
fn plain_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    !path.contains("..") && !path.contains('\\') && !["%2e", "%2f", "%5c"].iter().any(|e| lower.contains(e))
}

/// The most redirects one download follows (GitHub's release files take one).
const MAX_REDIRECTS: usize = 5;

/// Whether a redirect to `url` is followed, when `previous` addresses were asked before it (the start address `start`
/// included, as reqwest counts them: the first redirect comes with one, the fifth with five). A request stays on the
/// host it started on: GitHub's go only where GitHub's files are, and the forge, which redirects nowhere, is followed
/// nowhere. An address of the address book is followed on its own host.
fn may_redirect(start: &str, previous: usize, url: &str) -> std::result::Result<(), String> {
    if previous > MAX_REDIRECTS {
        Err(format!("too many redirects (more than {MAX_REDIRECTS})"))
    } else if Host::of(start) == Some(Host::GitHub) && Host::GitHub.allows(url)
        || Host::of(start).is_none() && host_of(start).is_some() && host_of(start) == host_of(url)
    {
        Ok(())
    } else {
        Err(format!("Refusing a redirect to {url}"))
    }
}

/// A redirect is followed only where [`may_redirect`] takes it, and at most [`MAX_REDIRECTS`] times.
fn redirect_policy() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let start = attempt.previous().first().map(|url| url.as_str()).unwrap_or("");
        match may_redirect(start, attempt.previous().len(), attempt.url().as_str()) {
            Ok(()) => attempt.follow(),
            Err(refused) => attempt.error(refused),
        }
    })
}

/// What the launcher calls itself in every request: its name and its version, nothing of the PC.
pub(crate) fn user_agent() -> String {
    format!("Mandy-Launcher/{CURRENT_VERSION}")
}

pub(crate) fn http_client(timeout: Duration) -> Result<Client> {
    http_client_with(Duration::from_secs(15), timeout)
}

fn http_client_with(connect: Duration, timeout: Duration) -> Result<Client> {
    Client::builder()
        .connect_timeout(connect)
        .timeout(timeout)
        .redirect(redirect_policy())
        // GitHub's API refuses a request without one; no token is sent (its public API).
        .user_agent(user_agent())
        .build()
        .context("Creating HTTP client for updater")
}

/// At the launcher's start: ends or undoes an update cut short, then takes away what is left of the last one, beside this
/// exe and in the folder of `core_exe`.
pub fn clean_up_after_update(core_exe: &Path) {
    let Ok(exe) = std::env::current_exe() else { return };
    let own = exe.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let mut dirs: Vec<&Path> = [exe.parent(), core_exe.parent()].into_iter().flatten().collect();
    dirs.retain(|dir| !dir.as_os_str().is_empty());
    dirs.dedup();
    dirs.iter().for_each(|dir| clean_up(dir, own));
}

/// In `dir`: the files an update moved aside (`own` is the launcher's), and its unfinished ones. An update of 2.1.4 or
/// before kept no note: a file of its whose new one never came gets its old one back.
fn clean_up(dir: &Path, own: &str) {
    replace::recover(dir);
    // It could not be undone yet: what it needs stays.
    if dir.join(replace::NOTE).exists() {
        return;
    }
    let ours: Vec<&str> = RELEASE_FILES.iter().copied().chain([own]).filter(|name| !name.is_empty()).collect();
    for name in &ours {
        let (file, old) = (dir.join(name), replace::aside(&dir.join(name)));
        if old.is_file() && !file.exists() {
            let _ = fs::rename(&old, &file);
        }
    }
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        // `<name>.new`, `<name>.old`, and `<name>.old1` for one that still ran.
        let left = entry.file_name().to_str().and_then(|name| name.rsplit_once('.')).is_some_and(|(name, kind)| {
            let digits = kind.trim_start_matches("old");
            ours.contains(&name) && (kind == "new" || kind.starts_with("old") && digits.bytes().all(|b| b.is_ascii_digit()))
        });
        if left && entry.path().is_file() {
            let _ = fs::remove_file(entry.path());
        }
    }
    let native = ["native", "native/D3D12"];
    for folder in std::iter::once(dir.to_owned()).chain(RELEASE_FOLDERS.iter().chain(&native).map(|name| dir.join(name))) {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            if is_unfinished(&entry.file_name().to_string_lossy()) && entry.path().is_file() {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// The name `NamedTempFile` gives: `.tmp` and six letters or digits.
pub(crate) fn is_unfinished(name: &str) -> bool {
    name.strip_prefix(".tmp").is_some_and(|rest| rest.len() == 6 && rest.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Whether a leonida.exe of `dir` runs, whoever started it: Windows would let the update rename it under the game.
fn game_runs_in(dir: &Path) -> bool {
    game_runs(|folder| folder.is_some_and(|folder| crate::selfinstall::same_dir(folder, dir)))
}

/// Whether a leonida.exe runs from any folder: one this launcher did not start, or started before it was closed.
pub(crate) fn any_game_runs() -> bool {
    game_runs(|_| true)
}

/// Whether a leonida.exe runs whose folder `counts` (none when Windows does not say it).
#[cfg(windows)]
fn game_runs(counts: impl Fn(Option<&Path>) -> bool) -> bool {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows::{
        Win32::{
            Foundation::HANDLE,
            System::{
                Diagnostics::ToolHelp::{
                    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
                },
                Threading::{
                    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
                },
            },
        },
        core::PWSTR,
    };
    // SAFETY: each handle is owned as soon as it is made, and each buffer is this frame's.
    let owned = |handle: HANDLE| unsafe { OwnedHandle::from_raw_handle(handle.0) };
    let folder_of = |id: u32| {
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) }.ok()?;
        let _process = owned(process);
        let (mut path, mut length) = ([0u16; 1024], 1024);
        let text = PWSTR(path.as_mut_ptr());
        unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, text, &mut length) }.ok()?;
        Path::new(&String::from_utf16_lossy(&path[..length as usize])).parent().map(Path::to_owned)
    };
    let Ok(all) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else { return false };
    let _all = owned(all);
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut more = unsafe { Process32FirstW(all, &mut entry) }.is_ok();
    while more {
        // What follows the name's end is of the process before.
        let name = entry.szExeFile.split(|unit| *unit == 0).next().unwrap_or_default();
        if String::from_utf16_lossy(name).eq_ignore_ascii_case("leonida.exe")
            && counts(folder_of(entry.th32ProcessID).as_deref())
        {
            return true;
        }
        more = unsafe { Process32NextW(all, &mut entry) }.is_ok();
    }
    false
}

/// As on Windows, by the processes there are: Linux and macOS would let an update replace leonida.exe under the game, and the mods, the saves
/// and the cache change while it reads and writes them.
#[cfg(not(windows))]
fn game_runs(counts: impl Fn(Option<&Path>) -> bool) -> bool {
    crate::host::running_games().iter().any(|folder| counts(folder.as_deref()))
}

/// A code the interface words, as those of [`NoRelease`].
const GAME_RUNNING: &str = "game-running";

/// The update waits for the game's end.
pub(crate) fn ensure_game_closed(dir: &Path) -> Result<()> {
    ensure!(!game_runs_in(dir), "[{GAME_RUNNING}] leonida.exe runs in {}: close the game, then update again", dir.display());
    Ok(())
}

/// How long GitHub's API is left alone after it refused a request ([`RateLimited`]).
const RATE_LIMIT_HOLD: Duration = Duration::from_secs(15 * 60);

/// How long "nothing newer" holds: a launcher left open is told of a release that came out meanwhile.
const NOTHING_NEWER_HOLD: Duration = Duration::from_secs(5 * 60);

/// Where the lines about what the hosts say go: launcher.log ([`log_line`]).
pub(crate) type Log<'a> = &'a dyn Fn(&str);

/// What a check found: what the window is told, and what an install then takes.
#[derive(Clone, Debug)]
pub(crate) struct Checked {
    info: UpdateInfo,
    offer: Option<Offer>,
}

/// What the check found, kept so that one launch asks each host once: the start's check, a click on the version and the
/// install share it. That there is nothing newer is kept for [`NOTHING_NEWER_HOLD`] only. A check that failed is not kept; GitHub's refusal is, for [`RATE_LIMIT_HOLD`]: the forge is still
/// asked meanwhile.
pub(crate) struct LaunchCheck(Mutex<Kept>);

struct Kept {
    checked: Option<(Instant, Checked)>,
    refused: Option<Instant>,
}

static LAUNCH_CHECK: LaunchCheck = LaunchCheck::new();

impl LaunchCheck {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(Kept { checked: None, refused: None }))
    }

    /// What was found before, or what the hosts say now ([`check_with`]), `book` being read meanwhile. Two checks at the
    /// same time ask once.
    /// `last` is the book of the launch before: what it says is gone is not asked.
    fn check(
        &self,
        fetch: &dyn Fetch,
        last: &Known,
        book: impl FnOnce() -> Known + Send + 'static,
        log: Log<'_>,
    ) -> Result<Checked> {
        let mut kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, checked)) = &kept.checked
            && (checked.offer.is_some() || at.elapsed() < NOTHING_NEWER_HOLD)
        {
            return Ok(checked.clone());
        }
        let book = std::thread::spawn(book);
        let forge = Latest::ask(fetch, Host::Forge, last);
        let github = if kept.refused.is_some_and(|at| at.elapsed() < RATE_LIMIT_HOLD) {
            Latest::Silent(RateLimited("api.github.com".to_owned()).into())
        } else {
            let github = Latest::ask(fetch, Host::GitHub, last);
            kept.refused = github.is_rate_limited().then(Instant::now);
            github
        };
        let book = book.join().unwrap_or_else(|_| last.clone());
        let checked = check_with(fetch, &Sides { forge, github }.after(&book), &book, log)?;
        kept.checked = Some((Instant::now(), checked.clone()));
        Ok(checked)
    }

    /// After an install that failed: the release may have been replaced since, the next check asks again.
    fn forget_release(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).checked = None;
    }
}

/// The update there is, asked once per launch ([`LaunchCheck`]).
pub fn check(base: &Path) -> Result<UpdateInfo> {
    checked(base).map(|checked| checked.info)
}

fn checked(base: &Path) -> Result<Checked> {
    ensure_places(base)?;
    let last = address_book::last(base);
    let fetch = HttpFetch::new(http_client(Duration::from_secs(20))?, &last);
    let found = LAUNCH_CHECK.check(&fetch, &last, read_book(base), &|line| log_line(base, line));
    #[cfg(target_os = "macos")]
    let found = found.map(|checked| mac_app::for_a_mac(&fetch, checked, &|line| log_line(base, line)));
    found.map_err(|error| with_places(base, error))
}

/// An error for a launcher that knows no address of Mandy: nothing is asked of anybody.
pub(crate) fn ensure_places(base: &Path) -> Result<()> {
    if address_book::nowhere(base) { Err(anyhow!("no list of places").context(NoRelease::NoPlaces)) } else { Ok(()) }
}

/// An error that says that no host answers, with where Mandy can be looked for: the window says it (`releaseError.ts`).
pub(crate) fn with_places(base: &Path, error: anyhow::Error) -> anyhow::Error {
    match no_answer(&error) {
        Some(why) => {
            let places = address_book::last(base).shown();
            if places.is_empty() { error } else { error.context(format!("[{}] at {};", why.code(), places.join(", "))) }
        }
        None => error,
    }
}

/// Reads the address book, on a thread of its own: its lines go to launcher.log.
fn read_book(base: &Path) -> impl FnOnce() -> Known + Send + 'static {
    let base = base.to_owned();
    move || address_book::current(&base, &|line| log_line(&base, line))
}

/// Why, when the error says that no host answers.
pub(crate) fn no_answer(error: &anyhow::Error) -> Option<NoRelease> {
    error.downcast_ref::<NoRelease>().copied().filter(|why| matches!(why, NoRelease::Unreachable | NoRelease::RateLimited))
}

/// The update there is, by the rules at the top of this file.
fn check_with(fetch: &dyn Fetch, sides: &Sides, book: &Known, log: Log<'_>) -> Result<Checked> {
    let offer = decide(fetch, sides, CURRENT_VERSION, book, log)?;
    let page = |known: &Known, version: &str| known.repositories().first().map(|one| release_page(one, version)).unwrap_or_default();
    let mut info = UpdateInfo {
        current_version: CURRENT_VERSION.to_owned(),
        latest_version: CURRENT_VERSION.to_owned(),
        update_available: false,
        release_name: String::new(),
        release_url: page(book, CURRENT_VERSION),
        notes: String::new(),
        asset_size: None,
        installed: None,
    };
    if let Some(offer) = &offer {
        info.latest_version = offer.version.clone();
        info.update_available = true;
        info.release_url = page(book, &offer.version);
        if let Some(release) = sides.announced(&offer.version) {
            info.release_name = release.name.clone();
            info.notes = release.notes.clone();
        }
        info.asset_size = offer.size;
    }
    Ok(Checked { info, offer })
}

/// A release a host announces as its latest.
struct Announced {
    /// `2.0.0`, of the tag `v2.0.0`.
    version: String,
    name: String,
    notes: String,
    /// It lists mandy-win64.zip.
    has_zip: bool,
    /// The zip's size, when the host says it.
    size: Option<u64>,
    /// GitHub's own SHA-256 of the zip.
    digest: Option<String>,
}

/// What a host answers about its latest release.
enum Latest {
    Release(Announced),
    /// The repository answers, but its latest release is not a version of Mandy.
    NoVersion,
    /// The repository is gone, or has no release at all ([`NotFound`]).
    Gone,
    /// It cannot be reached, refuses, or answers something that cannot be read.
    Silent(anyhow::Error),
    /// The list has none, or it is no longer Mandy's, whatever it answers ([`Known::is_gone`]).
    Left,
}

impl Latest {
    fn ask(fetch: &dyn Fetch, host: Host, book: &Known) -> Self {
        let Some(latest) = host.latest_api().filter(|latest| !book.is_gone(latest)) else { return Latest::Left };
        let body = match fetch.text(&latest, 4 * 1024 * 1024) {
            Ok(body) => body,
            Err(error) if is_not_found(&error) => return Latest::Gone,
            Err(error) => return Latest::Silent(error),
        };
        let release: ReleaseJson = match serde_json::from_str(&body) {
            Ok(release) => release,
            Err(error) => return Latest::Silent(anyhow!(error).context("Reading its latest release")),
        };
        let Some(version) = release.tag_name.strip_prefix('v').and_then(number_of) else {
            return Latest::NoVersion;
        };
        let zip = release.assets.iter().find(|asset| asset.name == ASSET_NAME);
        Latest::Release(Announced {
            version,
            name: if release.name.trim().is_empty() { release.tag_name.clone() } else { release.name },
            notes: release.body,
            has_zip: zip.is_some(),
            size: zip.map(|zip| zip.size).filter(|&size| size > 0),
            digest: zip.and_then(|zip| zip.digest.as_deref()).and_then(|digest| digest.strip_prefix("sha256:")).and_then(sha256_of),
        })
    }

    /// Why the host is not waited for; `None` when its repository answers.
    fn silence(&self) -> Option<String> {
        match self {
            Latest::Release(_) | Latest::NoVersion => None,
            Latest::Gone => Some("no release of Mandy there any more".to_owned()),
            Latest::Silent(error) => Some(format!("{error:#}")),
            Latest::Left => Some("not a place of Mandy".to_owned()),
        }
    }

    fn is_rate_limited(&self) -> bool {
        matches!(self, Latest::Silent(error) if is_rate_limited(error))
    }
}

/// What both hosts answer about their latest release.
pub(crate) struct Sides {
    forge: Latest,
    github: Latest,
}

impl Sides {
    /// Asks the forge, then GitHub.
    pub(crate) fn ask(fetch: &dyn Fetch, book: &Known) -> Self {
        Self { forge: Latest::ask(fetch, Host::Forge, book), github: Latest::ask(fetch, Host::GitHub, book) }
    }

    /// Without the word of a host that `book`, read meanwhile, says is no longer Mandy's.
    fn after(self, book: &Known) -> Self {
        let without = |latest: Latest, host: Host| if host.repository().is_none_or(|home| book.is_gone(home)) { Latest::Left } else { latest };
        Self { forge: without(self.forge, Host::Forge), github: without(self.github, Host::GitHub) }
    }

    /// The host is no place of Mandy: nothing is downloaded from it.
    fn left(&self, host: Host) -> bool {
        let latest = if host == Host::Forge { &self.forge } else { &self.github };
        matches!(latest, Latest::Left)
    }

    fn releases(&self) -> impl Iterator<Item = &Announced> {
        [&self.forge, &self.github].into_iter().filter_map(|latest| match latest {
            Latest::Release(release) => Some(release),
            _ => None,
        })
    }

    /// What a host announces of `version`, the forge's words first.
    fn announced(&self, version: &str) -> Option<&Announced> {
        self.releases().find(|release| release.version == version)
    }

    /// The versions announced that are newer than `current`, the newest first.
    pub(crate) fn newer_than(&self, current: &str) -> Vec<String> {
        let mut versions: Vec<String> =
            self.releases().map(|release| release.version.clone()).filter(|version| is_newer(current, version)).collect();
        versions.sort_by_key(|version| std::cmp::Reverse(rank(version)));
        versions.dedup();
        versions
    }

    fn no_answer(&self, forge: &str, github: &str) -> anyhow::Error {
        let why = if self.github.is_rate_limited() { NoRelease::RateLimited } else { NoRelease::Unreachable };
        anyhow!("{}: {forge}; {}: {github}", Host::Forge.name(), Host::GitHub.name()).context(why)
    }
}

/// What a host says of one version.
enum Word {
    /// It has it: the SHA-256 of its zip.
    Has(String),
    /// Its repository answers, and does not vouch for the version (why): it is not offered.
    Lacks(String),
    /// It is not waited for (why): the other host is enough.
    Silent(String),
}

impl std::fmt::Display for Word {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Word::Has(sha256) => write!(f, "has it ({sha256})"),
            Word::Lacks(why) => f.write_str(why),
            Word::Silent(why) => write!(f, "does not answer ({why})"),
        }
    }
}

impl Word {
    /// The host's SHA256SUMS.txt of `version` says it, `latest` being what the host's API answered.
    fn ask(fetch: &dyn Fetch, host: Host, latest: &Latest, version: &str) -> Self {
        let silence = latest.silence();
        // The forge's files are where its API is. GitHub's are on another host, not under its API's limit of requests:
        // when only the API is out, they still say whether GitHub has the version.
        if let Some(why) = &silence
            && (host == Host::Forge || matches!(latest, Latest::Gone | Latest::Left))
        {
            return Word::Silent(why.clone());
        }
        let announced = match latest {
            Latest::Release(release) if release.version == version => Some(release),
            _ => None,
        };
        let no_zip = || Word::Lacks(format!("has it without {ASSET_NAME}"));
        if announced.is_some_and(|release| !release.has_zip) {
            return no_zip();
        }
        let error = match fetch.text(&host.file(version, CHECKSUMS_NAME), MAX_CHECKSUMS) {
            Ok(sums) => return parse_checksum(&sums, ASSET_NAME).map_or_else(no_zip, Word::Has),
            Err(error) => error,
        };
        if is_not_found(&error) {
            // With its API out, a GitHub that still serves its latest release is there, and lacks this one. One that
            // does not is gone, or refuses here too.
            let newest = format!("{}/releases/latest/download/{CHECKSUMS_NAME}", host.repository().unwrap_or_default());
            match silence {
                Some(why) if fetch.text(&newest, MAX_CHECKSUMS).is_err() => Word::Silent(why),
                _ => Word::Lacks("does not have it".to_owned()),
            }
        } else if let Some(digest) = announced.and_then(|release| release.digest.clone()) {
            Word::Has(digest)
        } else if silence.is_none() && announced.is_none() {
            // Its API answers and does not name this version, and nothing else can tell.
            Word::Lacks(format!("cannot say whether it has it ({error:#})"))
        } else {
            Word::Silent(format!("{error:#}"))
        }
    }
}

/// Where a zip is downloaded from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Host(Host),
    /// An address of the address book.
    Address(String),
}

impl Source {
    fn zip(&self, version: &str) -> String {
        self.file(version, ASSET_NAME)
    }

    /// (An address of the book is one file's.)
    fn file(&self, version: &str, name: &str) -> String {
        match self {
            Source::Host(host) => host.file(version, name),
            Source::Address(address) => address.clone(),
        }
    }

    fn name(&self) -> &str {
        match self {
            Source::Host(host) => host.name(),
            Source::Address(address) => host_of(address).unwrap_or(address),
        }
    }
}

/// The release to go to from `current`: a newer one, or none. The rules are at the top of this file.
pub(crate) fn decide(fetch: &dyn Fetch, sides: &Sides, current: &str, known: &Known, log: Log<'_>) -> Result<Option<Offer>> {
    let book = known.book().filter(|book| is_newer(current, &book.version));
    let beyond = book.map_or(current, |book| &book.version);
    let silent = sides.forge.silence().zip(sides.github.silence());
    if known.signed_only {
        for version in sides.newer_than(beyond) {
            log(&format!("v{version}: announced, and in no signed address book: not offered"));
        }
        // Nobody reached at all is said as it is, not as "up to date".
        return match (book, silent) {
            (Some(book), _) => {
                log(&format!("The signed address book decides: v{}", book.version));
                Ok(Some(from_book(sides, known)))
            }
            (None, Some((forge, github))) if !known.fresh => Err(sides.no_answer(&forge, &github)),
            _ => Ok(None),
        };
    }
    let found = match &silent {
        Some((forge, github)) => Err(sides.no_answer(forge, github)),
        None => find(fetch, sides, &sides.newer_than(beyond), log),
    };
    if known.fresh {
        // Two voices agree now. Only both places of releases together go over them.
        if let Ok(Some(offer)) = found {
            if offer.both {
                log(&format!("v{}: newer than the address book, and both places of releases have it: taken from them", offer.version));
                return Ok(Some(offer));
            }
            log(&format!("v{}: newer than the address book, but one place alone has it: not taken", offer.version));
        }
        log(&book.map_or_else(|| "The address book decides: nothing newer".to_owned(), |book| format!("The address book decides: v{}", book.version)));
        return Ok(book.map(|_| from_book(sides, known)));
    }
    match (found, book) {
        (Ok(Some(offer)), _) => {
            log(&format!("No address book agreed on now: the places of releases decide, v{}", offer.version));
            Ok(Some(offer))
        }
        (_, Some(book)) => {
            log(&format!("No address book agreed on now: the last one decides, v{}", book.version));
            Ok(Some(from_book(sides, known)))
        }
        (found, None) => found,
    }
}

/// The release of the book, from its hosts in their order, then from the places of releases: the SHA-256 is the book's.
fn from_book(sides: &Sides, known: &Known) -> Offer {
    let book = known.book().expect("a book was found");
    let mut sources: Vec<Source> = known.downloads().into_iter().map(Source::Address).collect();
    for host in Host::BOTH.into_iter().filter(|host| !sides.left(*host)).map(Source::Host) {
        if !sources.iter().any(|source| source.zip(&book.version) == host.zip(&book.version)) {
            sources.push(host);
        }
    }
    Offer { file: ASSET_NAME, version: book.version.clone(), sha256: book.sha256.clone(), sources, size: Some(book.size), both: false }
}

/// The release a standalone launcher of `version` installs, and whether its own was looked for and is not there: the one the
/// places agree on, when it is that one or a newer one, else its own.
pub(crate) fn find_own(fetch: &dyn Fetch, version: &str, known: &Known, log: Log<'_>) -> Result<Option<(Offer, bool)>> {
    let sides = Sides::ask(fetch, known);
    if let Some(offer) = decide(fetch, &sides, version, known, log).ok().flatten().filter(|_| known.fresh) {
        return Ok(Some((offer, false)));
    }
    if known.book().is_some_and(|book| book.version == version) {
        return Ok(Some((from_book(&sides, known), false)));
    }
    if known.signed_only {
        return Ok(decide(fetch, &sides, version, known, log)?.map(|offer| (offer, true)));
    }
    match find(fetch, &sides, &[version.to_owned()], log) {
        Ok(Some(offer)) => return Ok(Some((offer, false))),
        Err(error) if no_answer(&error).is_none() => return Err(error),
        _ => {}
    }
    Ok(decide(fetch, &sides, version, known, log)?.map(|offer| (offer, true)))
}

/// A release that may be installed ([`find`]).
#[derive(Clone, Debug)]
pub(crate) struct Offer {
    /// The file taken from it: mandy-win64.zip, or Linux's launcher.
    pub file: &'static str,
    pub version: String,
    /// What the SHA-256 of that file must be, wherever it comes from.
    pub sha256: String,
    /// Where the zip is taken from, and where from when that fails: the host that has it, the forge when both do, then the
    /// address book's.
    pub sources: Vec<Source>,
    /// The zip's size, when a host says it.
    pub size: Option<u64>,
    /// Both places of releases say that it is the file of that version.
    both: bool,
}

impl Offer {
    /// The addresses of the address book among its sources: what the client may open besides the two hosts.
    pub(crate) fn addresses(&self) -> Vec<String> {
        let address = |source: &Source| match source {
            Source::Address(address) => Some(address.clone()),
            Source::Host(_) => None,
        };
        self.sources.iter().filter_map(address).collect()
    }
}

/// The first of `versions` that every place of releases that answers has, with one SHA-256. What the hosts say of each goes to `log`.
/// An error when a version is not the same on both, or when neither host answers about it.
fn find(fetch: &dyn Fetch, sides: &Sides, versions: &[String], log: Log<'_>) -> Result<Option<Offer>> {
    let (ours, theirs) = (Host::Forge, Host::GitHub);
    for version in versions {
        let forge = Word::ask(fetch, ours, &sides.forge, version);
        let github = Word::ask(fetch, theirs, &sides.github, version);
        let said = format!("v{version}: {} {forge}, {} {github}", ours.name(), theirs.name());
        let both = matches!((&forge, &github), (Word::Has(_), Word::Has(_)));
        let (sha256, hosts) = match (forge, github) {
            (Word::Has(forge), Word::Has(github)) if forge != github => {
                return Err(anyhow!("{said}").context(NoRelease::FilesDiffer));
            }
            (Word::Has(sha256), Word::Has(_) | Word::Silent(_)) => (sha256, [ours, theirs]),
            (Word::Silent(_), Word::Has(sha256)) => (sha256, [theirs, ours]),
            (Word::Silent(forge), Word::Silent(github)) => return Err(sides.no_answer(&forge, &github)),
            _ => {
                log(&format!("{said}: not offered until both have it"));
                continue;
            }
        };
        log(&said);
        let size = sides.announced(version).and_then(|release| release.size);
        let sources = hosts.into_iter().filter(|host| !sides.left(*host)).map(Source::Host).collect();
        return Ok(Some(Offer { file: ASSET_NAME, version: version.clone(), sha256, sources, size, both }));
    }
    Ok(None)
}

/// The most a SHA256SUMS.txt may weigh.
const MAX_CHECKSUMS: u64 = 1024 * 1024;

/// Reads a URL: HTTP through reqwest in the launcher, a table of answers in the tests (no network).
pub(crate) trait Fetch {
    /// The body as a stream, and its length when the server says it. An answer that is not a success is an error.
    fn open(&self, url: &str) -> Result<(Box<dyn Read>, Option<u64>)>;

    /// The body as text, at most `limit` bytes: a host's description of its latest release, or checksums.
    fn text(&self, url: &str, limit: u64) -> Result<String> {
        let (reader, _) = self.open(url)?;
        read_text(reader, url, limit)
    }

    /// [`Fetch::open`] for a host given up when it is too slow ([`Stall`]): no wait for the answer or for a piece of
    /// the body lasts longer than `stall.window`, and the connection is made with a short timeout. The rate itself is
    /// checked by the reader's caller. The tests' tables answer at once: `open`.
    fn open_guarded(&self, url: &str, stall: Stall) -> Result<(Box<dyn Read>, Option<u64>)> {
        let _ = stall;
        self.open(url)
    }
}

/// A piece of an answer read by [`pump`]'s thread.
enum Piece {
    Head(Result<Option<u64>>),
    Data(Vec<u8>),
    End,
    Failed(std::io::Error),
}

/// Opens and reads an answer on a thread of its own, so that no wait lasts longer than `wait`: the answer not there by
/// then is a host that cannot be reached (`host`), and a body that sends nothing for that long fails its read with a
/// timeout. The thread ends at its next piece once the reader is dropped, or with the client's own timeout.
fn pump<F>(open: F, host: String, wait: Duration) -> Result<(Box<dyn Read>, Option<u64>)>
where
    F: FnOnce() -> Result<(Box<dyn Read + Send>, Option<u64>)> + Send + 'static,
{
    use std::sync::mpsc::{RecvTimeoutError, sync_channel};
    let (tx, rx) = sync_channel::<Piece>(16);
    std::thread::spawn(move || {
        let (mut reader, length) = match open() {
            Ok(opened) => opened,
            Err(error) => {
                let _ = tx.send(Piece::Head(Err(error)));
                return;
            }
        };
        if tx.send(Piece::Head(Ok(length))).is_err() {
            return;
        }
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let piece = match reader.read(&mut buffer) {
                Ok(0) => Piece::End,
                Ok(n) => Piece::Data(buffer[..n].to_vec()),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => Piece::Failed(error),
            };
            let last = !matches!(piece, Piece::Data(_));
            if tx.send(piece).is_err() || last {
                return;
            }
        }
    });
    match rx.recv_timeout(wait) {
        Ok(Piece::Head(Ok(length))) => Ok((Box::new(Pumped { rx, wait, pending: Vec::new(), at: 0, done: false }), length)),
        Ok(Piece::Head(Err(error))) => Err(error),
        Ok(_) => bail!("{host} answered out of order"),
        Err(RecvTimeoutError::Timeout) => {
            Err(anyhow!("no answer within {} s", wait.as_secs_f32()).context(Unreachable(host)))
        }
        Err(RecvTimeoutError::Disconnected) => Err(anyhow!("the download stopped").context(Unreachable(host))),
    }
}

/// The body [`pump`]'s thread reads.
struct Pumped {
    rx: std::sync::mpsc::Receiver<Piece>,
    wait: Duration,
    pending: Vec<u8>,
    at: usize,
    done: bool,
}

impl Read for Pumped {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::sync::mpsc::RecvTimeoutError;
        while self.at == self.pending.len() {
            if self.done {
                return Ok(0);
            }
            match self.rx.recv_timeout(self.wait) {
                Ok(Piece::Data(bytes)) => (self.pending, self.at) = (bytes, 0),
                Ok(Piece::End) => self.done = true,
                Ok(Piece::Failed(error)) => return Err(error),
                Ok(Piece::Head(_)) => return Err(std::io::Error::other("answer out of order")),
                Err(RecvTimeoutError::Timeout) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        format!("nothing received for {} s", self.wait.as_secs_f32()),
                    ));
                }
                Err(RecvTimeoutError::Disconnected) => return Err(std::io::Error::other("the download stopped")),
            }
        }
        let n = buf.len().min(self.pending.len() - self.at);
        buf[..n].copy_from_slice(&self.pending[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

fn read_text(reader: Box<dyn Read>, url: &str, limit: u64) -> Result<String> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_to_end(&mut bytes).with_context(|| format!("Reading {url}"))?;
    ensure!(bytes.len() as u64 <= limit, "The answer of {url} is too large");
    String::from_utf8(bytes).with_context(|| format!("Reading {url}"))
}

pub(crate) struct HttpFetch {
    client: Client,
    /// The address book's downloads: opened too, those very addresses.
    also: Vec<String>,
    /// The hosts that are no longer Mandy's: never opened.
    gone: Vec<String>,
}

/// The longest a small answer (a release's description, SHA256SUMS.txt) takes, whatever the client's own timeout (five
/// minutes for the zip).
const SMALL_ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

/// What an answer that is not a success (HTTP `status`) says of `host`; `None` for a success.
fn status_error(status: u16, url: &str, host: String) -> Option<anyhow::Error> {
    let error = anyhow!("{url} returned HTTP {status}");
    match status {
        200..=299 => None,
        404 | 410 | 451 => Some(NotFound(format!("{url} (HTTP {status})")).into()),
        403 | 429 => Some(error.context(RateLimited(host))),
        500..=599 => Some(error.context(Unreachable(host))),
        _ => Some(error),
    }
}

impl HttpFetch {
    pub(crate) fn new(client: Client, book: &Known) -> Self {
        Self { client, also: Vec::new(), gone: book.gone().to_vec() }
    }

    pub(crate) fn with(self, also: Vec<String>) -> Self {
        Self { also, ..self }
    }

    fn ensure_known(&self, url: &str) -> Result<()> {
        ensure!(!place::is_gone(url, &self.gone), "Refusing to connect to a host that is no longer Mandy's: {url}");
        ensure!(Host::of(url).is_some() || self.also.iter().any(|known| known == url), "Refusing to connect to an unknown host: {url}");
        Ok(())
    }

    fn send(&self, url: &str, timeout: Option<Duration>) -> Result<(Box<dyn Read + Send>, Option<u64>)> {
        self.ensure_known(url)?;
        let host = url.trim_start_matches("https://").split('/').next().unwrap_or(url).to_owned();
        let mut request = self.client.get(url).header("Accept", "application/json, application/octet-stream, */*");
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        let response = match request.send() {
            Ok(response) => response,
            // A redirect refused (redirect_policy) is an answer, not a host that cannot be reached.
            Err(error) if error.is_redirect() => return Err(error).with_context(|| format!("Connecting to {url}")),
            Err(error) => return Err(anyhow!(error).context(Unreachable(host)).context(format!("Connecting to {url}"))),
        };
        if let Some(error) = status_error(response.status().as_u16(), url, host) {
            return Err(error);
        }
        let length = response.content_length();
        Ok((Box::new(response), length))
    }
}

impl Fetch for HttpFetch {
    fn open(&self, url: &str) -> Result<(Box<dyn Read>, Option<u64>)> {
        let (reader, length) = self.send(url, None)?;
        Ok((reader, length))
    }

    fn open_guarded(&self, url: &str, stall: Stall) -> Result<(Box<dyn Read>, Option<u64>)> {
        self.ensure_known(url)?;
        // Its own client: a short connection timeout; the total one bounds how long the thread can stay behind.
        let client = http_client_with(FIRST_HOST_CONNECT_TIMEOUT, Duration::from_secs(300))?;
        let fetch = HttpFetch { client, also: self.also.clone(), gone: self.gone.clone() };
        let host = url.trim_start_matches("https://").split('/').next().unwrap_or(url).to_owned();
        let owned = url.to_owned();
        pump(move || fetch.send(&owned, None), host, stall.window)
    }

    fn text(&self, url: &str, limit: u64) -> Result<String> {
        let (reader, _) = self.send(url, Some(SMALL_ANSWER_TIMEOUT))?;
        read_text(reader, url, limit)
    }
}

/// How a download goes: stage, message, bytes so far, total when known.
pub(crate) type Progress<'a> = &'a dyn Fn(&str, String, u64, Option<u64>);

fn emit_progress(app: &AppHandle, stage: &str, message: impl Into<String>, bytes: u64, total: Option<u64>) {
    let _ = app.emit(
        "update-progress",
        UpdateProgress {
            stage: stage.to_owned(),
            message: message.into(),
            bytes,
            total,
            fallback: None,
        },
    );
}

/// The progress stage of a line that says where a file comes from, or that the download moves to the other host: it
/// goes to launcher.log ([`log_line`]). The update card, which shows a translated text per stage, is not sent it; the
/// install box shows its message as it shows the others.
pub(crate) const SOURCE_STAGE: &str = "source";

/// Appends `[updater] text` to `<base>\logs\launcher.log` (the launcher's log, see `process.rs`). Best effort.
pub(crate) fn log_line(base: &Path, text: &str) {
    let logs = base.join("logs");
    let _ = fs::create_dir_all(&logs);
    if let Ok(mut log) = fs::OpenOptions::new().create(true).append(true).open(logs.join("launcher.log")) {
        let _ = writeln!(log, "[updater] {}", address_book::unsaid(text));
    }
}

fn download_verified_zip(
    app: &AppHandle,
    client: &Client,
    offer: &Offer,
    dir: &Path,
    base: &Path,
) -> Result<NamedTempFile> {
    let fetch = HttpFetch::new(client.clone(), &address_book::last(base)).with(offer.addresses());
    download_verified_zip_with(&fetch, offer, Some(dir), &|stage, message, bytes, total| {
        if stage == SOURCE_STAGE {
            log_line(base, &message);
        } else {
            emit_progress(app, stage, message, bytes, total)
        }
    })
}

/// A failure on this PC (the temporary file), not of the host: the other host is not tried for it.
#[derive(Debug)]
struct LocalFailure(String);

impl std::fmt::Display for LocalFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LocalFailure {}

fn local(what: &'static str) -> impl FnOnce(std::io::Error) -> anyhow::Error {
    move |error| {
        let said = format!("{}{what}", replace::code(&error));
        anyhow::Error::new(error).context(LocalFailure(said))
    }
}

/// A download given up because it was under the rate of [`Stall`].
#[derive(Debug)]
struct TooSlow(String);

impl std::fmt::Display for TooSlow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TooSlow {}

/// Downloads mandy-win64.zip of `offer` from `host` into a temporary file, within the size limit, and gives it only when
/// its SHA-256 is the offer's. With `stall`, the download is given up when it is that slow ([`Stall`]).
fn download_zip_from(
    fetch: &dyn Fetch,
    offer: &Offer,
    source: &Source,
    dir: Option<&Path>,
    progress: Progress<'_>,
    stall: Option<Stall>,
) -> Result<NamedTempFile> {
    let url = source.file(&offer.version, offer.file);
    let (host, expected_hash) = (source.name(), &offer.sha256);
    let downloading = format!("Downloading Mandy v{} from {host}…", name_of(&offer.version));
    progress("downloading", downloading.clone(), 0, offer.size);
    let (mut response, length) = match stall {
        Some(stall) => fetch.open_guarded(&url, stall),
        None => fetch.open(&url),
    }
    .with_context(|| format!("Downloading {}", offer.file))?;
    let total = length.or(offer.size);
    if let Some(len) = total {
        ensure!(len <= MAX_RELEASE_ZIP, "Update archive exceeds size limit");
    }

    let mut temp = dir
        .map(NamedTempFile::new_in)
        .unwrap_or_else(NamedTempFile::new)
        .or_else(|_| NamedTempFile::new())
        .map_err(local("Creating temporary download file"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut downloaded = 0u64;
    let mut last_emit = Instant::now();
    let (mut window_start, mut window_bytes) = (Instant::now(), 0u64);
    loop {
        let n = response
            .read(&mut buffer)
            .context("Reading update archive")?;
        if n == 0 {
            break;
        }
        downloaded += n as u64;
        if let Some(stall) = stall {
            window_bytes += n as u64;
            let elapsed = window_start.elapsed();
            if elapsed >= stall.window {
                if window_bytes < stall.min_bytes {
                    return Err(TooSlow(format!(
                        "{host} sent {window_bytes} bytes in {:.1} s, under {} KB/s: given up",
                        elapsed.as_secs_f32(),
                        stall.min_bytes / 1024 / stall.window.as_secs().max(1)
                    ))
                    .into());
                }
                (window_start, window_bytes) = (Instant::now(), 0);
            }
        }
        ensure!(
            downloaded <= MAX_RELEASE_ZIP,
            "Update archive exceeded size limit"
        );
        hasher.update(&buffer[..n]);
        temp.write_all(&buffer[..n]).map_err(local("Writing update archive"))?;
        if last_emit.elapsed() >= Duration::from_millis(100) {
            progress("downloading", downloading.clone(), downloaded, total);
            last_emit = Instant::now();
        }
    }
    temp.flush().map_err(local("Flushing update archive"))?;
    temp.as_file_mut().seek(SeekFrom::Start(0)).map_err(local("Rewinding update archive"))?;

    progress(
        "verifying",
        "Verifying SHA-256 checksum…".to_owned(),
        downloaded,
        total,
    );
    let actual_hash = format!("{:x}", hasher.finalize());
    ensure!(
        actual_hash.eq_ignore_ascii_case(expected_hash),
        "SHA-256 mismatch for {} from {host}: expected {expected_hash}, got {actual_hash}",
        offer.file
    );
    Ok(temp)
}

/// Downloads the mandy-win64.zip of `offer`: from its first source, and from the next one when that one does not have the
/// file, cannot be reached (HTTP 5xx), cuts the download, is too slow ([`FIRST_HOST_STALL`]: under about 100 KB/s for
/// 20 s, its connection given 10 s) or serves a zip with another SHA-256. When one was only slow and all the others
/// fail, it is taken again at its own pace. Wherever the zip comes from, it is given only with the offer's
/// SHA-256, within the size limits, and a temporary file goes otherwise. `dir` is where the temporary file is made (the
/// system's temporary folder when absent or not writable). Where the zip came from, and a switch of host, are told as
/// [`SOURCE_STAGE`] progress lines.
pub(crate) fn download_verified_zip_with(
    fetch: &dyn Fetch,
    offer: &Offer,
    dir: Option<&Path>,
    progress: Progress<'_>,
) -> Result<NamedTempFile> {
    download_verified_zip_tuned(fetch, offer, dir, progress, FIRST_HOST_STALL)
}

/// [`download_verified_zip_with`], the first host given up as slow as `stall` says.
fn download_verified_zip_tuned(
    fetch: &dyn Fetch,
    offer: &Offer,
    dir: Option<&Path>,
    progress: Progress<'_>,
    stall: Stall,
) -> Result<NamedTempFile> {
    let mut failures: Vec<(Source, anyhow::Error)> = Vec::new();
    let last = offer.sources.len().saturating_sub(1);
    let mut attempts: Vec<(Source, Option<Stall>)> =
        offer.sources.iter().enumerate().map(|(at, source)| (source.clone(), (at < last).then_some(stall))).collect();
    let mut next = 0;
    while let Some((host, stall)) = attempts.get(next).cloned() {
        next += 1;
        if let Some((failed, error)) = failures.last() {
            progress(
                SOURCE_STAGE,
                format!("{} did not give {} ({error:#}): downloading it from {} instead", failed.name(), offer.file, host.name()),
                0,
                None,
            );
        }
        match download_zip_from(fetch, offer, &host, dir, progress, stall) {
            Ok(temp) => {
                progress(
                    SOURCE_STAGE,
                    format!("{} of v{} from {}, SHA-256 checked", offer.file, name_of(&offer.version), host.name()),
                    0,
                    None,
                );
                return Ok(temp);
            }
            Err(error) if error.downcast_ref::<LocalFailure>().is_some() => return Err(error),
            Err(error) => {
                if error.downcast_ref::<TooSlow>().is_some() {
                    attempts.push((host.clone(), None));
                }
                failures.push((host, error));
            }
        }
    }
    let tried: Vec<String> = failures.iter().map(|(host, error)| format!("from {} ({error:#})", host.name())).collect();
    let error = anyhow!("{} of v{} could not be downloaded {}", offer.file, name_of(&offer.version), tried.join(", nor "));
    let nobody = failures.iter().all(|(_, error)| is_unreachable(error));
    Err(if nobody { error.context(NoRelease::Unreachable) } else { error })
}

/// The files of a release beside the launcher, and its folders.
const RELEASE_FILES: &[&str] = &[
    "mandy.exe",
    "leonida.exe",
    "mandy-launcher.exe",
    "LICENSE",
    "README.md",
    // Microsoft's Visual C++ runtime, shipped beside leonida.exe (app-local copy): the game's own imports.
    "vcruntime140.dll",
    "vcruntime140_1.dll",
    "msvcp140.dll",
    // The shipped pipeline list (recipes, no shader code), made before the game on a first start.
    "pipeline-recipes.bin",
    "CHANGELOG.md",
];
const RELEASE_FOLDERS: &[&str] = &["scripts", "licenses", "shader-replace"];

/// Relative path allowed to be extracted from a Mandy release archive.
/// Never touches `data/`, `cache/`, runtime DLL folders, `launcher-config.json`, or game files.
pub(crate) fn allowed_release_entry(raw: &str) -> Option<PathBuf> {
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim_start_matches("./");
    if trimmed.is_empty() || trimmed.ends_with('/') {
        return None;
    }
    let path = Path::new(trimmed);
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            _ => return None,
        }
    }
    let mut iter = clean.components();
    let first = iter.next()?.as_os_str().to_str()?;
    let second = iter.next();
    let known = if second.is_some() { RELEASE_FOLDERS } else { RELEASE_FILES };
    // The native engine's programs: these four and nothing else, for what is found beside them is run.
    let of_native = || crate::native_engine::FILES.iter().any(|file| clean == Path::new(file));
    (known.contains(&first) || of_native()).then_some(clean)
}

/// A release archive read whole and checked: every file whose name [`allowed_release_entry`] takes, within the size
/// limits; `mandy-launcher.exe` apart.
pub(crate) struct ReleaseFiles {
    pub entries: Vec<(PathBuf, Vec<u8>)>,
    pub launcher: Option<Vec<u8>>,
}

/// Reads every allowed entry of `archive_file` into memory (nothing is written: a bad entry fails before any file).
pub(crate) fn read_release_archive(archive_file: File) -> Result<ReleaseFiles> {
    let mut archive = ZipArchive::new(archive_file).context("Opening downloaded ZIP archive")?;
    let mut entries: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut launcher: Option<Vec<u8>> = None;

    for i in 0..archive.len() {
        let mut member = archive.by_index(i).context("Reading ZIP entry")?;
        if member.is_dir() {
            continue;
        }
        let Some(rel) = allowed_release_entry(member.name()) else {
            continue;
        };
        ensure!(
            member.size() <= MAX_RELEASE_MEMBER,
            "Archive member {} exceeds size limit",
            rel.display()
        );
        let mut bytes = Vec::with_capacity(member.size().min(MAX_RELEASE_MEMBER) as usize);
        member
            .by_ref()
            .take(MAX_RELEASE_MEMBER + 1)
            .read_to_end(&mut bytes)
            .with_context(|| format!("Extracting {}", rel.display()))?;
        ensure!(
            bytes.len() as u64 <= MAX_RELEASE_MEMBER,
            "Archive member {} exceeded size limit",
            rel.display()
        );
        if rel == Path::new(LAUNCHER_EXE) {
            launcher = Some(bytes);
        } else {
            entries.push((rel, bytes));
        }
    }

    ensure!(
        !entries.is_empty() || launcher.is_some(),
        "Downloaded release archive contained no Mandy files"
    );
    Ok(ReleaseFiles { entries, launcher })
}

/// Puts the files of `archive_file` in `install_dir`, all of them or none ([`replace`]), the launcher last. Gives the new
/// launcher's bytes, for one that runs from elsewhere, and whether there was a `mandy.exe`.
pub(crate) fn apply_archive(archive_file: File, install_dir: &Path) -> Result<(Option<Vec<u8>>, bool)> {
    let ReleaseFiles { mut entries, launcher } = read_release_archive(archive_file)?;
    let installed_mandy_exe = entries.iter().any(|(rel, _)| rel == Path::new("mandy.exe"));

    entries.extend(launcher.iter().map(|bytes| (PathBuf::from(LAUNCHER_EXE), bytes.clone())));
    place(install_dir, entries)?;
    Ok((launcher, installed_mandy_exe))
}

/// Puts `entries` in `dir`, all or none; but for the native engine's programs, which the game does not need: an antivirus
/// that takes one of them does not keep the player from the update. Its ones of before go then, as they fit the `leonida.exe`
/// of before, and the usual engine plays.
fn place(dir: &Path, entries: Vec<(PathBuf, Vec<u8>)>) -> Result<()> {
    let Err(error) = replace::replace_all(dir, &entries, |_, _| {}) else {
        let _ = fs::remove_file(dir.join(LEFT_OUT));
        return Ok(());
    };
    let (native, rest): (Vec<_>, Vec<_>) = entries.into_iter().partition(|(file, _)| is_native(file));
    // (`replace_all` put everything back. One that fails for another reason fails again, and says why.)
    // By its whole name in the folder: the game has a `D3D12Core.dll` of its own. And not for a full disk, nor for a file
    // another program holds, which are the player's to mend and take nothing away.
    let said = error.to_string();
    let its_own = native.iter().any(|(file, _)| said.contains(&*file.to_string_lossy()));
    if rest.is_empty() || !its_own || said.starts_with("[disk-full]") || said.starts_with("[in-use]") {
        return Err(error);
    }
    replace::replace_all(dir, &rest, |_, _| {})?;
    // (Before the older ones go: one that is held and stays is not offered then, `native_engine::is_there`.)
    let _ = fs::write(dir.join(LEFT_OUT), format!("{error:#}\n"));
    for (file, _) in &native {
        let _ = fs::remove_file(dir.join(file));
    }
    for file in crate::native_engine::FILES {
        let _ = fs::remove_file(dir.join(file));
    }
    Ok(())
}

/// Beside `leonida.exe` where the last update went on without the native engine: why.
pub(crate) const LEFT_OUT: &str = "native-left-out.txt";

fn is_native(file: &Path) -> bool {
    let shipped = file.strip_prefix(crate::native_engine::SHIPPED_IN).unwrap_or(file);
    crate::native_engine::FILES.iter().any(|native| shipped == Path::new(native))
}

/// Download, SHA-256 verify, extract, self-replace, and relaunch Mandy from the latest release (see [`check`]).
pub fn install_and_restart(app: &AppHandle, base: &Path, core_exe: &Path) -> Result<UpdateInfo> {
    let installed = install_latest(app, base, core_exe);
    if installed.is_err() {
        LAUNCH_CHECK.forget_release();
    }
    installed.map_err(|error| if error.to_string().contains("] at ") { error } else { with_places(base, error) })
}

/// The folder an update goes in: the game's, else the launcher's (for one the package manager installed, a folder of the
/// player's: `own`). The game is closed and the folder can be written, which is asked before a download that would be for
/// nothing.
fn folder_to_update(core_exe: &Path) -> Result<PathBuf> {
    let current_exe = std::env::current_exe().context("Locating current launcher executable")?;
    #[cfg(target_os = "linux")]
    let own = crate::selfinstall::is_packaged(&current_exe).then(crate::selfinstall::default_dir).flatten();
    #[cfg(not(target_os = "linux"))]
    let own: Option<PathBuf> = None;
    let install_dir =
        install_folder(core_exe, &current_exe, own.clone()).context("Could not determine Mandy install directory")?;
    // Only that one is made: the folder of a drive that is not there must not be.
    if own.as_ref() == Some(&install_dir) {
        fs::create_dir_all(&install_dir).map_err(|error| replace::said(&error, &install_dir))?;
    }
    ensure_game_closed(&install_dir)?;
    NamedTempFile::new_in(&install_dir).map_err(|error| replace::said(&error, &install_dir))?;
    Ok(install_dir)
}

/// The folder of `core_exe`, when one is set; else `own`, when the launcher's folder is not the player's; else that folder.
fn install_folder(core_exe: &Path, launcher: &Path, own: Option<PathBuf>) -> Option<PathBuf> {
    let folder_of = |exe: &Path| Some(exe).filter(|exe| !exe.as_os_str().is_empty()).and_then(Path::parent).map(Path::to_owned);
    folder_of(core_exe).or(own).or_else(|| folder_of(launcher))
}

/// Linux: an update may replace leonida.exe and its files alone (the launcher is the package manager's, was built by the
/// player, or could not be had), so the launcher's own version does not say what is installed. This file beside leonida.exe does: the player
/// may choose another folder, with another version in it.
pub(crate) const RUNTIME_VERSION_FILE: &str = "runtime-version.txt";

/// The version of the leonida.exe in `folder`, as far as an update or an install noted it: the file itself does not say.
pub fn runtime_version(folder: &Path) -> Option<String> {
    if folder.as_os_str().is_empty() {
        return None;
    }
    let text = fs::read_to_string(folder.join(RUNTIME_VERSION_FILE)).ok()?;
    Some(text.trim().to_owned()).filter(|version| is_version(version))
}

#[cfg(any(not(windows), test))]
pub fn note_runtime_version(folder: &Path, version: &str) -> Result<()> {
    fs::write(folder.join(RUNTIME_VERSION_FILE), version).context("Noting the installed version")
}

/// `info` against the runtime in use (`core_exe`), whose version is its own here: an update may have made it newer than
/// this launcher, and going back to an older version ([`OLDER`]) older. Then the way up again is an update, to this
/// launcher's version when there is none after it.
#[cfg(target_os = "linux")]
pub fn against_installed_runtime(mut info: UpdateInfo, core_exe: &Path) -> UpdateInfo {
    if let Some(version) = core_exe.parent().and_then(runtime_version) {
        info.current_version = version;
        info.update_available = is_newer(&info.current_version, &info.latest_version);
    }
    info
}

/// The version of Mandy the player has: this launcher's, and on Linux that of the runtime in use.
fn version_in_use(base: &Path) -> String {
    let of_runtime = || runtime_version(Config::saved_in(base)?.paths.leonida_exe.parent()?);
    Some(()).filter(|()| cfg!(target_os = "linux")).and_then(|()| of_runtime()).unwrap_or_else(|| CURRENT_VERSION.to_owned())
}

/// The release of this launcher's own version, for a runtime that went back to an older one.
#[cfg(target_os = "linux")]
fn own_release(base: &Path) -> Result<Option<Offer>> {
    let log = |line: &str| log_line(base, line);
    let known = address_book::current(base, &log);
    let fetch = HttpFetch::new(http_client(Duration::from_secs(20))?, &known);
    let sides = Sides::ask(&fetch, &known);
    if known.signed_only {
        return Ok(known.book().filter(|book| book.version == CURRENT_VERSION).map(|_| from_book(&sides, &known)));
    }
    find(&fetch, &sides, &[CURRENT_VERSION.to_owned()], &log).map_err(|error| with_places(base, error))
}

#[cfg(not(target_os = "linux"))]
pub fn against_installed_runtime(info: UpdateInfo, _core_exe: &Path) -> UpdateInfo {
    info
}

/// A Mac: the whole app is changed, and starts again.
#[cfg(target_os = "macos")]
fn install_latest(app: &AppHandle, base: &Path, _core_exe: &Path) -> Result<UpdateInfo> {
    let Checked { info, offer } = checked(base)?;
    let Some(offer) = offer.filter(|_| info.update_available) else { bail!("Mandy v{} is already up to date", info.current_version) };
    let exe = std::env::current_exe().context("Locating current launcher executable")?;
    let there = mac_app::app_of(&exe).with_context(|| format!("{} is in no app", exe.display()))?;
    mac_app::ensure_place(&there)?;
    let closed = || {
        ensure!(!any_game_runs(), "[{GAME_RUNNING}] the game runs: close it, then update again");
        Ok(())
    };
    closed()?;
    let client = http_client(Duration::from_secs(900))?;
    // What every place agrees on is Windows' zip, which says what the Mac's installer has to be. Nothing else of it is taken.
    let zip = download_verified_zip(app, &client, &offer, &std::env::temp_dir(), base)?;
    let sum = mac_app::sum_in(zip.reopen().context("Reopening the release")?)?.with_context(|| format!("Mandy v{} has nothing for a Mac", offer.version))?;
    drop(zip);
    let own = beside(&offer, MAC_NAME, sum);
    let fetch = HttpFetch::new(client, &address_book::last(base)).with(own.addresses());
    let installer = download_verified_zip_with(&fetch, &own, Some(&std::env::temp_dir()), &|stage, message, bytes, total| {
        if stage == SOURCE_STAGE { log_line(base, &message) } else { emit_progress(app, stage, message, bytes, total) }
    })?;
    // The download takes minutes: started meanwhile?
    closed()?;
    emit_progress(app, "installing", format!("Installing Mandy v{}…", offer.version), 0, None);
    mac_app::put(installer.path(), &there, &offer.version)?;
    log_line(base, &format!("Mandy v{} is in the place of v{CURRENT_VERSION}: {}", offer.version, there.display()));
    emit_progress(app, "restarting", format!("Updated to v{} — restarting Mandy…", offer.version), 0, None);
    std::process::Command::new("/usr/bin/open").arg("-n").arg(&there).spawn().with_context(|| format!("Starting {}", there.display()))?;
    app.exit(0);
    Ok(UpdateInfo { update_available: false, ..info })
}

#[cfg(not(target_os = "macos"))]
fn install_latest(app: &AppHandle, base: &Path, core_exe: &Path) -> Result<UpdateInfo> {
    let Checked { info, offer } = checked(base)?;
    let info = against_installed_runtime(info, core_exe);
    #[cfg(target_os = "linux")]
    let offer = match offer {
        None if info.update_available => {
            Some(own_release(base)?.with_context(|| format!("Mandy v{} is not online now", name_of(CURRENT_VERSION)))?)
        }
        offer => offer,
    };
    let Some(offer) = offer.filter(|_| info.update_available) else {
        bail!("Mandy v{} is already up to date", name_of(&info.current_version))
    };

    let install_dir = folder_to_update(core_exe)?;
    let client = http_client(Duration::from_secs(300))?;
    let temp = download_verified_zip(app, &client, &offer, &install_dir, base)?;
    // The download takes minutes: started meanwhile, from a shortcut?
    ensure_game_closed(&install_dir)?;
    #[cfg(target_os = "linux")]
    let launcher = {
        // (This launcher's own version: it is there.)
        let launcher = if is_newer(CURRENT_VERSION, &offer.version) {
            new_linux_launcher(app, &client, &offer, &temp, &install_dir, base)
        } else {
            Ok(None)
        };
        // That download took its time too.
        ensure_game_closed(&install_dir)?;
        launcher
    };
    let installed = apply_and_restart(app, base, &install_dir, temp, &info.latest_version)?;
    #[cfg(target_os = "linux")]
    match launcher {
        Ok(None) => {}
        Ok(Some((bytes, exe))) => match linux_launcher::put(&bytes, &exe) {
            Ok(()) => start_new_launcher(app, base, &exe, &info.latest_version),
            Err(error) => log_line(base, &format!("The launcher stays the one there is: {error:#}")),
        },
        // It may be there next time: the version is not noted as installed, so it is offered again.
        Err(error) => {
            log_line(base, &format!("The launcher could not be downloaded, and stays the one there is for now: {error:#}"));
            note_runtime_version(&install_dir, CURRENT_VERSION)?;
        }
    }
    // Linux: when the launcher did not start again, its window is told that there is nothing left to install.
    Ok(UpdateInfo { update_available: cfg!(windows), installed, ..info })
}

/// Linux: `file`, which every release has beside its zip and whose SHA-256 this launcher knows itself: from the places of the
/// address book, else from those of releases, where it is taken from this launcher's own version.
#[cfg(target_os = "linux")]
pub(crate) fn fetch_beside(base: &Path, file: &'static str, sha256: &str, size: u64, dir: &Path, progress: Progress<'_>) -> Result<NamedTempFile> {
    ensure_places(base)?;
    let book = address_book::current(base, &|line| log_line(base, line));
    let offer = known_offer(&book, file, sha256, size);
    ensure!(!offer.sources.is_empty(), "This launcher knows no place that has {file}");
    let told = |stage: &str, message: String, bytes: u64, total: Option<u64>| {
        if stage == SOURCE_STAGE { log_line(base, &message) } else { progress(stage, message, bytes, total) }
    };
    let fetch = HttpFetch::new(http_client(Duration::from_secs(300))?, &book).with(offer.addresses());
    download_verified_zip_with(&fetch, &offer, Some(dir), &told).map_err(|error| with_places(base, error))
}

#[cfg(any(target_os = "linux", test))]
fn known_offer(book: &Known, file: &'static str, sha256: &str, size: u64) -> Offer {
    let addresses = book.downloads().into_iter().map(Source::Address);
    let sources = addresses.chain(Host::BOTH.into_iter().filter(|host| host.repository().is_some()).map(Source::Host)).collect();
    let zip = Offer { file: ASSET_NAME, version: CURRENT_VERSION.to_owned(), sha256: String::new(), sources, size: None, both: false };
    Offer { size: Some(size), ..beside(&zip, file, sha256.to_owned()) }
}

/// Linux: the launcher of the release in `temp`, checked, and where it goes: in the place of this one. None: the release
/// has none, or this one is the package manager's or in a folder that cannot be written.
#[cfg(target_os = "linux")]
fn new_linux_launcher(
    app: &AppHandle,
    client: &Client,
    offer: &Offer,
    temp: &NamedTempFile,
    dir: &Path,
    base: &Path,
) -> Result<Option<(Vec<u8>, PathBuf)>> {
    // (Asked before it is replaced: the system says "deleted" of it then.)
    let Some(exe) = std::env::current_exe().ok().filter(|exe| !crate::selfinstall::is_packaged(exe)) else { return Ok(None) };
    if let Some(Err(error)) = exe.parent().map(NamedTempFile::new_in) {
        log_line(base, &format!("The launcher stays the one there is, its folder cannot be written: {error}"));
        return Ok(None);
    }
    let Some(sum) = linux_launcher::sum_in(temp.reopen().context("Reopening the release")?)? else { return Ok(None) };
    let own = beside(offer, LINUX_NAME, sum);
    let fetch = HttpFetch::new(client.clone(), &address_book::last(base)).with(own.addresses());
    let bytes = linux_launcher::fetch(&fetch, &own, dir, &|stage, message, bytes, total| {
        if stage == SOURCE_STAGE { log_line(base, &message) } else { emit_progress(app, stage, message, bytes, total) }
    })?;
    Ok(Some((bytes, exe)))
}

#[cfg(target_os = "linux")]
fn start_new_launcher(app: &AppHandle, base: &Path, exe: &Path, version: &str) {
    emit_progress(app, "restarting", format!("Updated to v{} — restarting Mandy…", name_of(version)), 0, None);
    crate::single_instance::release();
    match crate::process::command(exe).spawn() {
        Ok(_) => app.exit(0),
        Err(error) => log_line(base, &format!("The new launcher did not start: {error}")),
    }
}

/// Puts the release in `temp`, checked, in `install_dir`, and starts the new launcher in the place of this one. On Linux
/// this one goes on, and gets the game's runtime that is there now.
fn apply_and_restart(
    app: &AppHandle,
    base: &Path,
    install_dir: &Path,
    temp: NamedTempFile,
    version: &str,
) -> Result<Option<PathBuf>> {
    // Before the install: it renames the file this process runs from.
    #[cfg(windows)]
    let current_exe = std::env::current_exe().context("Locating current launcher executable")?;
    emit_progress(app, "installing", format!("Installing Mandy v{}…", name_of(version)), 0, None);
    let archive_file = temp.reopen().context("Reopening downloaded update archive")?;
    let (launcher_bytes, installed_mandy_exe) = apply_archive(archive_file, install_dir)?;
    drop(temp);

    // Migrate saved launcher-config.json from legacy leonida.exe -> mandy.exe if applicable.
    if installed_mandy_exe {
        if let Ok(mut cfg) = Config::load(base)
            && crate::config::migrate_core_exe(&mut cfg.paths, Some(install_dir))
        {
            let _ = cfg.save(base);
        }
        // Best-effort cleanup of stale leonida.exe when mandy.exe is now installed alongside it.
        let legacy = install_dir.join("leonida.exe");
        if legacy.is_file() && install_dir.join("mandy.exe").is_file() {
            let _ = fs::remove_file(&legacy);
        }
    }

    // Linux: the zip holds no launcher for it (`updater/linux_launcher.rs` has one). The runtime is replaced.
    #[cfg(not(windows))]
    {
        let _ = launcher_bytes;
        #[cfg(target_os = "linux")]
        note_runtime_version(install_dir, version)?;
        let runtime = install_dir.join(if installed_mandy_exe { "mandy.exe" } else { GAME_RUNTIME });
        if let Ok(mut cfg) = Config::load(base)
            && cfg.paths.leonida_exe.as_os_str().is_empty()
        {
            cfg.paths.leonida_exe = runtime.clone();
            let _ = cfg.save(base);
        }
        emit_progress(app, "done", format!("Updated runtime files to v{}", name_of(version)), 0, None);
        Ok(Some(runtime))
    }

    #[cfg(windows)]
    {
        let mut relaunch_target = current_exe.clone();
        if let Some(new_launcher) = launcher_bytes {
            relaunch_target = install_dir.join(LAUNCHER_EXE);
            // Started under another name, or from another folder: that one is replaced too, as best it can.
            if !crate::selfinstall::same_dir(&relaunch_target, &current_exe)
                && let (Some(folder), Some(name)) = (current_exe.parent(), current_exe.file_name())
            {
                match replace::replace_all(folder, &[(name.into(), new_launcher)], |_, _| {}) {
                    // Its settings are beside it: the one in the install folder would not find them.
                    Ok(()) if folder == base && !crate::selfinstall::same_dir(folder, install_dir) => {
                        relaunch_target = current_exe.clone();
                    }
                    Ok(()) => {}
                    Err(error) => log_line(base, &format!("{} stays the old one: {error:#}", current_exe.display())),
                }
            }
        }

        emit_progress(
            app,
            "restarting",
            format!("Updated to v{} — restarting Mandy…", name_of(version)),
            0,
            None,
        );

        crate::single_instance::release();
        process::command(&relaunch_target)
            .spawn()
            .with_context(|| format!("Relaunching {}", relaunch_target.display()))?;
        app.exit(0);
        Ok(None)
    }
}

/// Whether a zip the player gives is Mandy's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    /// The very file of that version, as the hosts or the address book have it.
    Official,
    /// Nobody could be asked, or nobody has that version: the player decides.
    Unknown,
    /// That version has another file: it is not installed.
    Another,
}

/// A zip the player gave, looked at: what the window says of it before anything is installed.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GivenZip {
    path: PathBuf,
    sha256: String,
    pub version: String,
    current_version: String,
    pub origin: Origin,
    older: bool,
}

/// The last zip looked at: the only one [`install_zip`] takes, as it was then.
static GIVEN: Mutex<Option<GivenZip>> = Mutex::new(None);

/// What starts the message about a file that is no zip of Mandy, for the interface to word.
const NOT_MANDY: &str = "not-mandy";

/// Looks at a zip the player gave: that it is one of Mandy, its version (its launcher's), and whether it is the official
/// file. Nothing is written.
pub fn look_at_zip(base: &Path, path: &Path) -> Result<GivenZip> {
    ensure!(!cfg!(target_os = "macos"), "[{NOT_MANDY}] {ASSET_NAME} is Windows': a Mac takes {MAC_NAME}");
    let not_mandy = |why: &str| anyhow!("[{NOT_MANDY}] {}: {why}", path.display());
    let file = File::open(path).with_context(|| format!("Opening {}", path.display()))?;
    ensure!(file.metadata().is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_RELEASE_ZIP), not_mandy("no release has this size"));
    let release = read_release_archive(file).map_err(|error| not_mandy(&format!("{error:#}")))?;
    let version = release_version(&release).map_err(|error| not_mandy(&format!("{error:#}")))?;
    ensure!(is_version(&version), not_mandy(&format!("{version} is no version of Mandy")));
    let (_, sha256) = selfinstall::file_digest(path)?;
    let log = |line: &str| log_line(base, line);
    let known = address_book::current(base, &log);
    let fetch = HttpFetch::new(http_client(Duration::from_secs(20))?, &known);
    let origin = origin_of(&fetch, &version, &sha256, &known, &log);
    log(&format!("a zip given by hand, v{version} ({sha256}): {origin:?}"));
    let current_version = version_in_use(base);
    let older = is_newer(&version, &current_version);
    let given = GivenZip { path: path.to_owned(), sha256, version, current_version, origin, older };
    *GIVEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(given.clone());
    Ok(given)
}

/// The versions the player may go back to, newest first and from 2.2.0 on, each with its day and the SHA-256 of its
/// mandy-win64.zip. They are written here, when this version is made: no host nor address book can have another old file
/// installed in their name.
pub(crate) const OLDER: &[(&str, &str, &str)] = &[
    ("2.2.6", "2026-12-31", "4a832c468de706f89933ab65e6006a190121138a708ce78eb2cc658d0bfba5d7"),
    ("2.2.5", "2026-12-30", "e74793a0e112336446534672a170f0ca9eaad13720ebbb6b805e532007ba4ef9"),
    ("2.2.4", "2026-12-29", "623ca2c3a828252f4ec4f632fb496433f6e3a3ea46b763063297756cb622631a"),
    ("2.2.3", "2026-12-28", "0da5cb6c1a9e0b08b5da2294a6d4c3fecf17f8793c966d5254136b8207d57584"),
    ("2.2.2", "2026-12-27", "b868e8940e34640861322a70f3ac99c872649502a987ee84c545d8b060d1c486"),
    ("2.2.1", "2026-12-25", "eee33be65a8a3b085af9933c18b0271c1648a992624edc19929419bbd94ffa3c"),
    ("2.2.0", "2026-12-24", "a7b8a80d3343e8710ac26f71f8108cf5fa04c019a349bddb4bd1705a973f8148"),
];

/// The first version released for Linux. Those before it run under Proton without what was mended for it: on NVIDIA's
/// driver the game may not get past its loading screen.
const FIRST_FOR_LINUX: &str = "2.2.2";

/// Those of [`OLDER`] offered on this system.
fn older_here(linux: bool) -> Vec<(&'static str, &'static str, &'static str)> {
    OLDER.iter().copied().filter(|(version, ..)| !linux || !is_newer(version, FIRST_FOR_LINUX)).collect()
}

/// A version the player can go back to, and the day it came out (`2026-12-25`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Older {
    version: &'static str,
    date: &'static str,
}

/// Those of `older` that a host still has, with that very file.
fn still_there(fetch: &dyn Fetch, known: &Known, older: &[(&'static str, &'static str, &str)], log: Log<'_>) -> Result<Vec<Older>> {
    let sides = Sides::ask(fetch, known);
    let (mut there, mut silent) = (Vec::new(), None);
    for (version, date, sha256) in older {
        let forge = Word::ask(fetch, Host::Forge, &sides.forge, version);
        let github = Word::ask(fetch, Host::GitHub, &sides.github, version);
        log(&format!("v{version}, to go back to: {} {forge}, {} {github}", Host::Forge.name(), Host::GitHub.name()));
        if [&forge, &github].into_iter().any(|word| matches!(word, Word::Has(has) if has == sha256)) {
            there.push(Older { version, date });
        } else if let (Word::Silent(forge), Word::Silent(github)) = (&forge, &github) {
            silent = Some(sides.no_answer(forge, github));
        }
    }
    match silent {
        Some(error) if there.is_empty() => Err(error),
        _ => Ok(there),
    }
}

/// The versions the player can go back to now.
pub fn older_versions(base: &Path) -> Result<Vec<Older>> {
    // (They are Windows' and Linux'.)
    if cfg!(target_os = "macos") {
        return Ok(Vec::new());
    }
    ensure_places(base)?;
    let log = |line: &str| log_line(base, line);
    let known = address_book::current(base, &log);
    let fetch = HttpFetch::new(http_client(Duration::from_secs(20))?, &known);
    still_there(&fetch, &known, &older_here(cfg!(target_os = "linux")), &log).map_err(|error| with_places(base, error))
}

/// Where the zips of [`OLDER`] are kept between their download and their install.
fn older_folder() -> PathBuf {
    std::env::temp_dir().join("mandy-previous")
}

/// The zip of `version` whose SHA-256 is known here: from the forge, and from GitHub when that fails. What they say of it
/// is not asked, since nothing but that file is kept.
fn offer_of(sides: &Sides, (version, sha256): (&str, &str)) -> Offer {
    let sources = Host::BOTH.into_iter().filter(|host| !sides.left(*host)).map(Source::Host).collect();
    Offer { file: ASSET_NAME, version: version.to_owned(), sha256: sha256.to_owned(), sources, size: None, both: false }
}

/// Downloads one of the versions of [`OLDER`], for the player who wants it back, and looks at it as at a zip they gave:
/// nothing is installed before they say so ([`install_zip`]). One downloaded already is not downloaded again.
pub fn fetch_older(app: &AppHandle, base: &Path, version: &str) -> Result<GivenZip> {
    let offered = older_here(cfg!(target_os = "linux")).into_iter().find(|(known, ..)| *known == version);
    let older = offered.map(|(known, _, sha256)| (known, sha256)).context("No version to go back to")?;
    let folder = older_folder();
    let path = folder.join(format!("mandy-{}.zip", older.0));
    let there = selfinstall::file_digest(&path).is_ok_and(|(_, sha256)| sha256 == older.1);
    if !there {
        ensure_places(base)?;
        fs::create_dir_all(&folder).map_err(local("Keeping the zip"))?;
        let log = |line: &str| log_line(base, line);
        let known = address_book::current(base, &log);
        let client = http_client(Duration::from_secs(300))?;
        let offer = offer_of(&Sides::ask(&HttpFetch::new(client.clone(), &known), &known), older);
        let temp = download_verified_zip(app, &client, &offer, &folder, base)?;
        temp.persist(&path).map_err(|error| error.error).map_err(local("Keeping the zip"))?;
    }
    let mut given = look_at_zip(base, &path)?;
    // The one looked at is the one known here, whether or not a site could be asked.
    ensure!(given.sha256 == older.1, "{} has changed meanwhile", path.display());
    given.origin = Origin::Official;
    *GIVEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(given.clone());
    Ok(given)
}

/// The version of a release: the one Windows shows for its launcher. The game has to be there too.
fn release_version(release: &ReleaseFiles) -> Result<String> {
    ensure!(release.entries.iter().any(|(rel, _)| rel == Path::new(GAME_RUNTIME)), "it has no {GAME_RUNTIME}");
    let launcher = release.launcher.as_ref().with_context(|| format!("it has no {LAUNCHER_EXE}"))?;
    let mut exe = NamedTempFile::new().map_err(local("Reading its version"))?;
    exe.write_all(launcher).and_then(|()| exe.flush()).map_err(local("Reading its version"))?;
    // Closed: Windows does not read the version of a file that is open for writing.
    let exe = exe.into_temp_path();
    selfinstall::file_version(&exe).with_context(|| format!("its {LAUNCHER_EXE} has no version"))
}

/// What the address book says of the file of `version`, or the places of releases when it is about another version.
fn origin_of(fetch: &dyn Fetch, version: &str, sha256: &str, known: &Known, log: Log<'_>) -> Origin {
    let same = |official: &str| if official == sha256 { Origin::Official } else { Origin::Another };
    if let Some(book) = known.book().filter(|book| book.version == version) {
        return same(&book.sha256);
    }
    if known.signed_only {
        let written = OLDER.iter().find(|(older, ..)| *older == version);
        return written.map_or(Origin::Unknown, |(_, _, official)| same(official));
    }
    match find(fetch, &Sides::ask(fetch, known), &[version.to_owned()], log) {
        Ok(Some(offer)) => same(&offer.sha256),
        Err(error) if error.downcast_ref::<NoRelease>() == Some(&NoRelease::FilesDiffer) => Origin::Another,
        _ => Origin::Unknown,
    }
}

/// Installs the zip [`look_at_zip`] looked at last, if it is still the same file, as an update: all of it or nothing, and
/// not while the game runs. What it gives is [`apply_and_restart`]'s.
pub fn install_zip(app: &AppHandle, base: &Path, core_exe: &Path, path: &Path) -> Result<Option<PathBuf>> {
    let given = GIVEN.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let given = given.filter(|given| given.path == path && given.origin != Origin::Another).context("This file was not looked at")?;
    let install_dir = folder_to_update(core_exe)?;
    emit_progress(app, "verifying", "Verifying SHA-256 checksum…", 0, None);
    // Installed from a copy: the file itself may be on a USB stick, or change meanwhile.
    let mut temp = NamedTempFile::new_in(&install_dir).map_err(local("Copying the zip"))?;
    let mut from = File::open(path).with_context(|| format!("Opening {}", path.display()))?;
    std::io::copy(&mut from, &mut temp).and_then(|_| temp.flush()).map_err(local("Copying the zip"))?;
    let (_, sha256) = selfinstall::file_digest(temp.path())?;
    ensure!(sha256 == given.sha256, "{} has changed since it was looked at: give it again", path.display());
    log_line(base, &format!("installing v{} from a zip given by hand ({sha256}, {:?})", given.version, given.origin));
    // The one downloaded to go back is of no more use: the copy is what is installed.
    if path.parent() == Some(older_folder().as_path()) {
        drop(from);
        let _ = fs::remove_file(path);
    }
    apply_and_restart(app, base, &install_dir, temp, &given.version)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    #[test]
    fn the_program_goes_beside_the_one_in_use_else_in_a_folder_the_player_can_write() {
        let (launcher, own) = (Path::new("/usr/bin/Mandy"), PathBuf::from("/home/player/Mandy"));
        let chosen = Path::new("/games/Mandy/leonida.exe");
        assert_eq!(install_folder(chosen, launcher, Some(own.clone())), Some("/games/Mandy".into()));
        assert_eq!(install_folder(Path::new(""), launcher, Some(own.clone())), Some(own));
        // Not a package: beside the launcher, as before.
        let unpacked = Path::new("/home/player/Mandy/Mandy");
        assert_eq!(install_folder(Path::new(""), unpacked, None), Some("/home/player/Mandy".into()));
        assert_eq!(install_folder(chosen, unpacked, None), Some("/games/Mandy".into()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_updated_runtime_is_not_offered_again() {
        let games = tempfile::tempdir().unwrap();
        let (updated, other) = (games.path().join("one").join(GAME_RUNTIME), games.path().join("two").join(GAME_RUNTIME));
        for folder in ["one", "two"] {
            fs::create_dir(games.path().join(folder)).unwrap();
        }
        let info = |latest: &str| UpdateInfo {
            current_version: "2.1.4".into(),
            latest_version: latest.into(),
            update_available: is_newer("2.1.4", latest),
            release_name: String::new(),
            release_url: String::new(),
            notes: String::new(),
            asset_size: None,
            installed: None,
        };
        assert!(against_installed_runtime(info("2.1.5"), &updated).update_available);
        note_runtime_version(updated.parent().unwrap(), "2.1.5").unwrap();
        let same = against_installed_runtime(info("2.1.5"), &updated);
        assert_eq!((same.current_version.as_str(), same.update_available), ("2.1.5", false));
        assert!(against_installed_runtime(info("2.1.6"), &updated).update_available);
        // Another folder chosen since has its own version, and one never updated has none.
        assert!(against_installed_runtime(info("2.1.5"), &other).update_available);
        assert!(against_installed_runtime(info("2.1.5"), Path::new("")).update_available);
        // Gone back to an older one: the version of this launcher is the way up again.
        note_runtime_version(other.parent().unwrap(), "2.1.3").unwrap();
        let back = against_installed_runtime(info("2.1.4"), &other);
        assert_eq!((back.current_version.as_str(), back.update_available), ("2.1.3", true));
    }

    #[test]
    fn the_version_in_use_is_that_of_the_runtime_where_it_has_its_own() {
        let base = tempfile::tempdir().unwrap();
        assert_eq!(version_in_use(base.path()), CURRENT_VERSION);
        let mut config = Config::default();
        config.paths.leonida_exe = base.path().join(GAME_RUNTIME);
        config.save(base.path()).unwrap();
        assert_eq!(version_in_use(base.path()), CURRENT_VERSION, "never noted");
        note_runtime_version(base.path(), "2.1.3").unwrap();
        assert_eq!(version_in_use(base.path()), if cfg!(target_os = "linux") { "2.1.3" } else { CURRENT_VERSION });
    }

    #[test]
    fn semver_ordering_handles_v_prefix_and_prereleases() {
        assert!(is_newer("0.1.1", "0.2.0"));
        assert!(is_newer("0.1.1", "v0.2.0"));
        assert!(is_newer("0.2.9", "0.2.10"));
        assert!(is_newer("2.0.7", "2.1.0"));
        assert!(is_newer("2.0.7", "v2.1.0"));
        assert!(!is_newer("2.1.0", "2.0.7"));
        assert!(is_newer("0.2.0-beta.1", "0.2.0"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.2.0", "0.1.9"));
        assert!(!is_newer("0.2.0", "0.2.0-rc.1"));
        assert!(!is_newer("0.2.0", "not-a-version"));
    }

    /// What a player reads and what every launcher compares: the ones up to 2.2.5 by the plain numbers.
    #[test]
    fn a_letter_is_a_repair_between_two_versions() {
        for (number, name) in [("2.2.602", "2.2.6b"), ("2.2.603", "2.2.6c"), ("2.2.626", "2.2.6z"), ("2.3.1202", "2.3.12b")] {
            assert_eq!(name_of(number), name);
            assert_eq!(number_of(name).as_deref(), Some(number));
            assert!(is_version(number), "a launcher up to 2.2.5 takes {number}");
            assert!(compare_versions("2.2.5", number) == Some(Ordering::Less), "and it is newer to it");
        }
        // Any other number is its own name.
        for plain in ["2.2.6", "2.2.10", "2.3.0", "2.2.600", "2.2.601", "2.2.627", "2.2.99"] {
            assert_eq!((name_of(plain), number_of(plain).as_deref()), (plain.to_owned(), Some(plain)));
        }
        for odd in ["", "b", "2.2.b", "2.2b", "2.2.6a", "2.2.6B", "2.2.6bb", "2.2.0b", "2.2.100b", "2.2.06b", "2.2.6.b", "latest", "2.2.6é"] {
            assert_eq!(number_of(odd), None, "{odd:?}");
        }
        let order = ["2.2.5", "2.2.6", "2.2.602", "2.2.603", "2.2.7", "2.2.10", "2.2.1002", "2.3.0", "2.3.102", "3.0.0"];
        for (at, one) in order.iter().enumerate() {
            for (other_at, other) in order.iter().enumerate() {
                assert_eq!(is_newer(one, other), at < other_at, "{one} and {other}");
            }
        }
        // A mod's own numbers are no such names.
        assert_eq!(compare_versions("1.4.99", "1.4.602"), Some(Ordering::Less));
        assert_eq!(compare_versions("1.4.602", "1.4.700"), Some(Ordering::Less));
    }

    /// The release of a repair has its name in the tag, and is found and downloaded by it.
    #[test]
    fn a_repair_is_offered_and_its_files_are_under_its_name() {
        assert!(Host::GitHub.file("9.0.602", ASSET_NAME).ends_with("/releases/download/v9.0.6b/mandy-win64.zip"));
        assert_eq!(release_page("https://forge.example/a/b", "9.0.602"), "https://forge.example/a/b/releases/tag/v9.0.6b");
        assert!(Host::Forge.allows(&Host::Forge.file("9.0.602", ASSET_NAME)));
    }

    #[test]
    fn parses_sha256sums_lines() {
        let hash = "6d8e088e9e26c112fccf49f4655b974637f537947412da59fe8942ec71a720ae";
        let text = format!("# release sums\n{hash}  mandy-win64.zip\n");
        assert_eq!(parse_checksum(&text, ASSET_NAME).as_deref(), Some(hash));
        let star = format!("{} *dist/mandy-win64.zip\n", hash.to_uppercase());
        assert_eq!(parse_checksum(&star, ASSET_NAME).as_deref(), Some(hash));
        assert_eq!(parse_checksum("badhash  mandy-win64.zip", ASSET_NAME), None);
    }

    /// SHA256SUMS.txt may list the standalone Mandy.exe too: the zip's own line is still the one read, whatever the
    /// order, and Mandy.exe's line is never taken for the zip's.
    #[test]
    fn a_sums_file_with_the_standalone_exe_still_gives_the_zips_line() {
        let (exe, zip) = ("11".repeat(32), "22".repeat(32));
        for text in [format!("{exe}  Mandy.exe\n{zip}  mandy-win64.zip\n"), format!("{zip}  mandy-win64.zip\n{exe}  Mandy.exe\n")] {
            assert_eq!(parse_checksum(&text, ASSET_NAME), Some(zip.clone()));
            assert_eq!(parse_checksum(&text, "Mandy.exe"), Some(exe.clone()));
        }
        assert_eq!(parse_checksum(&format!("{exe}  Mandy.exe\n"), ASSET_NAME), None);
    }

    /// What an update left goes at the next start; a file it had moved aside and never replaced comes back.
    #[test]
    fn what_an_update_left_is_cleaned_up() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::create_dir_all(at("shader-replace")).unwrap();
        fs::create_dir_all(at("data")).unwrap();
        let kept = ["leonida.exe", "Mandy.exe", "notes.old", "leonida.exe.older", "shader-replace/mine.old", ".tmpfile", "data/.tmpAb12Cd"];
        let gone = [
            "leonida.exe.old", "Mandy.exe.old", "mandy-launcher.exe.old1", "leonida.exe.new", ".tmpAb12Cd",
            "shader-replace/.tmpzZ90xY",
        ];
        for name in kept.iter().chain(&gone).chain(&["msvcp140.dll.old"]) {
            fs::write(at(name), name).unwrap();
        }
        clean_up(dir.path(), "Mandy.exe");
        for name in kept {
            assert_eq!(fs::read_to_string(at(name)).unwrap(), name);
        }
        for name in gone {
            assert!(!at(name).exists(), "{name}");
        }
        assert_eq!(fs::read_to_string(at("msvcp140.dll")).unwrap(), "msvcp140.dll.old", "its new one never came");
        assert!(!at("msvcp140.dll.old").exists());
    }

    /// A leonida.exe in `dir` that no launcher started: it waits for its input.
    #[cfg(windows)]
    pub(crate) fn a_game(dir: &Path) -> std::process::Child {
        use std::process::Stdio;
        let exe = dir.join("leonida.exe");
        fs::copy(Path::new(&std::env::var("SystemRoot").unwrap()).join("System32").join("cmd.exe"), &exe).unwrap();
        process::command(&exe).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap()
    }

    /// As Wine shows one in `/proc`: its Windows path for a command line, over another program's file.
    #[cfg(target_os = "linux")]
    pub(crate) fn a_game(dir: &Path) -> std::process::Child {
        use std::{os::unix::process::CommandExt, process::Stdio};
        std::process::Command::new("/bin/sh")
            .arg0(crate::linux::to_wine_path(&dir.join("leonida.exe")))
            .args(["-c", "read -r line"])
            .env("WINEPREFIX", dir)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap()
    }

    /// A leonida.exe that runs from the folder is found, one of another folder is not.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_game_that_runs_from_the_folder_holds_the_update() {
        let (dir, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        assert!(ensure_game_closed(dir.path()).is_ok());
        let mut child = a_game(dir.path());
        let found = (game_runs_in(dir.path()), game_runs_in(other.path()));
        let refused = ensure_game_closed(dir.path());
        // An import of saves waits for any game, from whatever folder.
        let any = any_game_runs();
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!((found, any), ((true, false), true));
        assert!(refused.unwrap_err().to_string().starts_with("[game-running] "));
        assert!(ensure_game_closed(dir.path()).is_ok(), "and it is over with the game");
    }

    #[test]
    fn visual_cpp_runtime_dlls_are_release_files() {
        for name in ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"] {
            assert_eq!(allowed_release_entry(name), Some(PathBuf::from(name)));
        }
        assert_eq!(allowed_release_entry("msvcp140_atomic_wait.dll"), None);
        assert_eq!(allowed_release_entry("bin/vcruntime140.dll"), None);
        assert_eq!(allowed_release_entry("pipeline-recipes.bin"), Some(PathBuf::from("pipeline-recipes.bin")));
    }

    /// Every address is one of Mandy's two repositories, each named in one place, and no other host is known.
    #[test]
    fn the_addresses_are_mandys_two_repositories() {
        let (forge, github) = (Host::Forge, Host::GitHub);
        assert_eq!(api(forge), "https://git.forge.example/api/v1/repos/Mandy/Mandy/releases/latest");
        assert_eq!(api(github), "https://api.github.com/repos/sample-team/mandy/releases/latest");
        assert_eq!(forge.file("2.0.5", ASSET_NAME), "https://git.forge.example/Mandy/Mandy/releases/download/v2.0.5/mandy-win64.zip");
        assert_eq!(github.file("2.0.5", CHECKSUMS_NAME), "https://github.com/sample-team/mandy/releases/download/v2.0.5/SHA256SUMS.txt");
        assert_eq!(release_page(forge.repository().unwrap(), "2.0.5"), "https://git.forge.example/Mandy/Mandy/releases/tag/v2.0.5");
        assert_eq!(release_page(github.repository().unwrap(), "2.0.5"), "https://github.com/sample-team/mandy/releases/tag/v2.0.5");
        for host in Host::BOTH {
            for url in [api(host), host.file("2.0.5", ASSET_NAME), host.file("2.0.5", CHECKSUMS_NAME)] {
                assert_eq!(Host::of(&url), Some(host), "{url}");
            }
        }
        // The mirror the versions up to 2.1.4 knew is gone from the launcher.
        for code in [include_str!("updater.rs"), include_str!("selfinstall.rs"), include_str!("message.rs"), include_str!("main.rs")] {
            assert!(!code.contains(concat!("clearfield", "swimming")));
        }
    }

    /// A release without a title or notes (`null`), and without a `digest` (the forge has none), still reads. The
    /// addresses an answer gives are not used.
    #[test]
    fn a_release_with_null_fields_is_read() {
        for (host, digest) in [(Host::Forge, None), (Host::GitHub, Some(format!("sha256:{}", "AB".repeat(32))))] {
            let json = serde_json::json!({
                "tag_name": "v9.0.0", "name": null, "body": null, "html_url": "https://evil.example/", "draft": false, "prerelease": false,
                "assets": [
                    {"name": "SHA256SUMS.txt", "size": 82, "browser_download_url": "https://evil.example/SHA256SUMS.txt"},
                    {"name": "mandy-win64.zip", "size": 123, "digest": digest, "browser_download_url": "https://evil.example/mandy-win64.zip"},
                ],
            });
            let fake = Table::new().with(&api(host), json.to_string().as_bytes());
            let Latest::Release(release) = Latest::ask(&fake, host, &Known::default()) else { panic!("{}", host.name()) };
            assert_eq!((release.version.as_str(), release.name.as_str(), release.notes.as_str()), ("9.0.0", "v9.0.0", ""));
            assert_eq!((release.size, release.digest), (Some(123), digest.map(|_| "ab".repeat(32))));
        }
    }

    pub(crate) fn api(host: Host) -> String {
        host.latest_api().unwrap()
    }

    /// The start of the addresses of GitHub's API, of GitHub's files, and of the forge.
    const GITHUB_API: &str = "https://api.github.com/";
    const GITHUB_FILES: &str = "https://github.com/";
    const FORGE: &str = "https://git.forge.example/";

    /// Answers from a table; the addresses that start with an entry of `down` fail as a host that cannot be reached, of
    /// `broken` answer HTTP 503, of `limited` HTTP 403, of `cut` drop the connection halfway through their body, of
    /// `slow` send it byte by byte. No network. Every address asked is noted.
    #[derive(Default)]
    pub(crate) struct Table {
        answers: std::collections::HashMap<String, Vec<u8>>,
        pub(crate) down: Vec<String>,
        broken: Vec<String>,
        limited: Vec<String>,
        pub(crate) cut: Vec<String>,
        slow: Vec<String>,
        pub(crate) asked: std::cell::RefCell<Vec<String>>,
        /// Addresses of the address book, opened besides the two hosts.
        known: Vec<String>,
    }

    /// A body that gives one byte every 20 ms.
    struct SlowReader(std::io::Cursor<Vec<u8>>);

    impl Read for SlowReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            std::thread::sleep(Duration::from_millis(20));
            let one = buf.len().min(1);
            self.0.read(&mut buf[..one])
        }
    }

    /// A body that stops with a reset connection once its bytes are read.
    struct CutReader(std::io::Cursor<Vec<u8>>);

    impl Read for CutReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match self.0.read(buf)? {
                0 => Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "connection reset")),
                n => Ok(n),
            }
        }
    }

    impl Table {
        pub(crate) fn new() -> Self {
            Self::default()
        }

        pub(crate) fn with(mut self, url: &str, body: &[u8]) -> Self {
            self.answers.insert(url.to_owned(), body.to_vec());
            self
        }

        /// `host` has the release v`version`, whatever it announces: `zip` and its SHA256SUMS.txt.
        pub(crate) fn has(self, host: Host, version: &str, zip: &[u8]) -> Self {
            self.with(&host.file(version, ASSET_NAME), zip).with(&host.file(version, CHECKSUMS_NAME), &sums_of(zip))
        }

        /// `host` has the release v`version` and announces it as its latest.
        pub(crate) fn publishes(self, host: Host, version: &str, zip: &[u8]) -> Self {
            let table = self.has(host, version, zip).with(&api(host), &release_json(&format!("v{}", name_of(version)), None));
            match host {
                Host::Forge => table,
                Host::GitHub => table.with(GITHUB_LATEST_SUMS, &sums_of(zip)),
            }
        }

        /// `host` fails as `how` says, whatever it has.
        pub(crate) fn without(mut self, host: Host, how: &str) -> Self {
            let addresses = match host {
                Host::Forge => vec![FORGE.to_owned()],
                Host::GitHub => vec![GITHUB_API.to_owned(), GITHUB_FILES.to_owned()],
            };
            match how {
                "down" => self.down.extend(addresses),
                "503" => self.broken.extend(addresses),
                "403" => self.limited.extend(addresses),
                "gone" | "not json" => {
                    self.answers.retain(|url, _| !addresses.iter().any(|start| url.starts_with(start)));
                    if how == "not json" {
                        self = self.with(&api(host), b"<html>");
                    }
                }
                _ => panic!("{how}"),
            }
            self
        }

        /// How many times `url` was asked.
        fn times(&self, url: &str) -> usize {
            self.asked.borrow().iter().filter(|asked| *asked == url).count()
        }
    }

    impl Fetch for Table {
        fn open(&self, url: &str) -> Result<(Box<dyn Read>, Option<u64>)> {
            self.asked.borrow_mut().push(url.to_owned());
            ensure!(Host::of(url).is_some() || self.known.iter().any(|known| known == url), "Refusing to connect to an unknown host: {url}");
            let hit = |list: &[String]| list.iter().any(|start| url.starts_with(start));
            if hit(&self.down) {
                return Err(anyhow!("connection timed out").context(Unreachable("host".to_owned())));
            }
            if hit(&self.broken) {
                return Err(anyhow!("{url} returned HTTP 503 Service Unavailable").context(Unreachable("host".to_owned())));
            }
            if hit(&self.limited) {
                return Err(anyhow!("{url} returned HTTP 403 Forbidden").context(RateLimited("host".to_owned())));
            }
            let bytes = self.answers.get(url).ok_or_else(|| NotFound(url.to_owned()))?.clone();
            let len = bytes.len() as u64;
            if hit(&self.slow) {
                return Ok((Box::new(SlowReader(std::io::Cursor::new(bytes))), Some(len)));
            }
            if hit(&self.cut) {
                let half = bytes[..bytes.len() / 2].to_vec();
                return Ok((Box::new(CutReader(std::io::Cursor::new(half))), Some(len)));
            }
            Ok((Box::new(std::io::Cursor::new(bytes)), Some(len)))
        }
    }

    const GITHUB_LATEST_SUMS: &str = "https://github.com/sample-team/mandy/releases/latest/download/SHA256SUMS.txt";

    /// A host's description of its latest release, of tag `tag`; `digest` as GitHub's API gives it.
    fn release_json(tag: &str, digest: Option<String>) -> Vec<u8> {
        serde_json::json!({"tag_name": tag, "name": format!("Mandy {tag}"), "body": "notes", "assets": [
            {"name": "mandy-win64.zip", "size": 13, "digest": digest},
            {"name": "SHA256SUMS.txt", "size": 82},
        ]})
        .to_string()
        .into_bytes()
    }

    pub(crate) fn sha256(zip: &[u8]) -> String {
        format!("{:x}", Sha256::digest(zip))
    }

    fn sums_of(zip: &[u8]) -> Vec<u8> {
        format!("{}  mandy-win64.zip\n", sha256(zip)).into_bytes()
    }

    fn other(host: Host) -> Host {
        if host == Host::Forge { Host::GitHub } else { Host::Forge }
    }

    /// What a check says (the update offered, or none), and the lines for the log.
    fn check_through(fetch: &Table) -> (Result<Option<Offer>>, Vec<String>) {
        let lines = std::cell::RefCell::new(Vec::new());
        let checked = check_with(fetch, &Sides::ask(fetch, &Known::default()), &Known::default(), &|line| lines.borrow_mut().push(line.to_owned()));
        let offer = checked.map(|Checked { info, offer }| {
            // The window is told of the offer and of no other version.
            assert_eq!(info.update_available, offer.is_some());
            assert_eq!(info.latest_version, offer.as_ref().map_or(CURRENT_VERSION, |offer| &offer.version));
            offer
        });
        (offer, lines.into_inner())
    }

    const ZIP: &[u8] = b"release 9.0.0";
    const EVIL: &[u8] = b"another program";

    /// The version offered, its zip, and the host the zip is first taken from.
    #[track_caller]
    fn assert_offer(fetch: &Table, version: &str, zip: &[u8], first: Host) {
        let offer = check_through(fetch).0.unwrap().expect("an update");
        assert_eq!((offer.version.as_str(), offer.sha256, offer.sources), (version, sha256(zip), [first, other(first)].map(Source::Host).to_vec()));
    }

    #[track_caller]
    fn assert_no_zip_asked(fetch: &Table) {
        assert!(!fetch.asked.borrow().iter().any(|url| url.ends_with(ASSET_NAME)), "no zip is downloaded");
    }

    #[track_caller]
    fn assert_no_update(fetch: &Table, logged: &str) {
        let (offer, lines) = check_through(fetch);
        assert!(offer.unwrap().is_none(), "{lines:?}");
        assert!(lines.iter().any(|line| line.starts_with(logged) && line.ends_with("not offered until both have it")), "{logged}: {lines:?}");
        assert_no_zip_asked(fetch);
    }

    #[track_caller]
    fn assert_refused(fetch: &Table) {
        let error = format!("{:#}", check_through(fetch).0.unwrap_err());
        assert!(error.starts_with("[files-differ] "), "{error}");
        assert_no_zip_asked(fetch);
    }

    /// Both hosts have the version with the same file: offered, from the forge first, each address asked once.
    #[test]
    fn a_version_both_hosts_have_is_offered() {
        let fake = Table::new().publishes(Host::Forge, "9.0.0", ZIP).publishes(Host::GitHub, "9.0.0", ZIP);
        let Checked { info, offer } = check_with(&fake, &Sides::ask(&fake, &Known::default()), &Known::default(), &|line| {
            let both = line.starts_with("v9.0.0: git.forge.example has it (") && line.contains("), GitHub has it (");
            assert!(both || line == "No address book agreed on now: the places of releases decide, v9.0.0", "{line}");
        })
        .unwrap();
        let offer = offer.unwrap();
        assert_eq!((offer.version.as_str(), offer.sha256, offer.sources, offer.size), ("9.0.0", sha256(ZIP), Host::BOTH.map(Source::Host).to_vec(), Some(13)));
        assert_eq!((info.latest_version.as_str(), info.release_name.as_str(), info.notes.as_str()), ("9.0.0", "Mandy v9.0.0", "notes"));
        assert_eq!((info.release_url, info.asset_size), (release_page(Host::Forge.repository().unwrap(), "9.0.0"), Some(13)));
        assert_eq!(
            *fake.asked.borrow(),
            [
                api(Host::Forge),
                api(Host::GitHub),
                Host::Forge.file("9.0.0", CHECKSUMS_NAME),
                Host::GitHub.file("9.0.0", CHECKSUMS_NAME)
            ]
        );
    }

    /// Nothing newer on either host: each is asked for its latest release, and for nothing more.
    #[test]
    fn nothing_newer_is_no_update() {
        for (forge, github) in [(CURRENT_VERSION, CURRENT_VERSION), (CURRENT_VERSION, "0.0.1"), ("0.0.1", CURRENT_VERSION)] {
            let fake = Table::new().publishes(Host::Forge, forge, ZIP).publishes(Host::GitHub, github, ZIP);
            assert!(check_through(&fake).0.unwrap().is_none());
            assert_eq!(*fake.asked.borrow(), [api(Host::Forge), api(Host::GitHub)]);
        }
    }

    /// The same version with another file on each host: refused, whichever host was changed.
    #[test]
    fn another_file_on_each_host_is_refused() {
        for changed in Host::BOTH {
            let fake = Table::new().publishes(changed, "9.0.0", EVIL).publishes(other(changed), "9.0.0", ZIP);
            assert_refused(&fake);
            // An older version they agree on does not make up for it.
            assert_refused(&fake.has(Host::Forge, "8.0.0", ZIP).has(Host::GitHub, "8.0.0", ZIP));
        }
    }

    /// A version on one host alone while the other answers: not offered, a line says so. The newest one both have is.
    #[test]
    fn a_version_on_one_host_alone_waits_for_the_other() {
        for ahead in Host::BOTH {
            let behind = other(ahead);
            let alone = || Table::new().publishes(ahead, "9.1.0", EVIL);
            assert_no_update(&alone().publishes(behind, CURRENT_VERSION, ZIP), "v9.1.0: ");
            // The other host announces an older version, still newer than this launcher.
            assert_offer(&alone().has(ahead, "9.0.0", ZIP).publishes(behind, "9.0.0", ZIP), "9.0.0", ZIP, Host::Forge);
            // That one has to be on both as well, and the same.
            assert_no_update(&alone().publishes(behind, "9.0.0", ZIP), "v9.0.0: ");
            assert_refused(&alone().has(ahead, "9.0.0", EVIL).publishes(behind, "9.0.0", ZIP));
            // The other host has the version too, without announcing it as its latest.
            assert_offer(&alone().has(behind, "9.1.0", EVIL).publishes(behind, "9.0.0", ZIP), "9.1.0", EVIL, Host::Forge);
            // The other host announces it, but its SHA256SUMS.txt is not there yet or says nothing of the zip.
            for sums in [None, Some(b"".as_slice()), Some(b"<html>")] {
                let mut fake = alone().publishes(behind, "9.1.0", EVIL);
                match sums {
                    None => drop(fake.answers.remove(&behind.file("9.1.0", CHECKSUMS_NAME))),
                    Some(text) => fake = fake.with(&behind.file("9.1.0", CHECKSUMS_NAME), text),
                }
                assert_no_update(&fake, "v9.1.0: ");
            }
            // Or its zip is not listed yet.
            let unlisted = br#"{"tag_name": "v9.1.0", "assets": [{"name": "SHA256SUMS.txt"}]}"#;
            assert_no_update(&alone().publishes(behind, "9.1.0", EVIL).with(&api(behind), unlisted), "v9.1.0: ");
        }
    }

    const OUTAGES: [&str; 5] = ["down", "503", "403", "gone", "not json"];

    /// A host that cannot be reached, refuses, is broken or lost the repository is not waited for: the other is enough,
    /// and the zip is first taken from it.
    #[test]
    fn a_host_that_does_not_answer_is_not_waited_for() {
        for out in Host::BOTH {
            for how in OUTAGES {
                let both = Table::new().publishes(out, "9.0.0", ZIP).publishes(other(out), "9.0.0", ZIP);
                assert_offer(&both.without(out, how), "9.0.0", ZIP, other(out));
            }
        }
    }

    /// Neither answers: no update, and an error the front end has a sentence for.
    #[test]
    fn without_either_host_there_is_no_update() {
        for forge in OUTAGES {
            for github in OUTAGES {
                let fake = Table::new().publishes(Host::Forge, "9.0.0", ZIP).publishes(Host::GitHub, "9.0.0", ZIP);
                let fake = fake.without(Host::Forge, forge).without(Host::GitHub, github);
                let error = format!("{:#}", check_through(&fake).0.unwrap_err());
                let code = if github == "403" { "[rate-limited] " } else { "[unreachable] " };
                assert!(error.starts_with(code), "forge {forge}, GitHub {github}: {error}");
            }
        }
    }

    /// GitHub's API is out (it refuses: 60 requests an hour for everyone behind one address) while its files are served:
    /// they still say whether GitHub has the version. That holds back neither a version published on both, nor any once
    /// GitHub has nothing of Mandy left.
    const NEW: &str = "https://new.example/mandy-win64.zip";

    /// What a check says with this address book.
    fn check_with_book(fetch: &Table, book: &Known) -> Result<Option<Offer>> {
        check_with(fetch, &Sides::ask(fetch, book), book, &|_| {}).map(|checked| checked.offer)
    }

    fn book(version: &str, zip: &[u8], fresh: bool) -> Known {
        address_book::tests::known(version, &sha256(zip), &[NEW], fresh)
    }

    /// The places of releases both silent: the book decides, agreed on now or kept, from its hosts, then from theirs in case.
    #[test]
    fn the_address_book_gives_the_update_when_no_host_answers() {
        for how in ["down", "503", "gone", "not json"] {
            let hosts = Table::new().without(Host::Forge, how).without(Host::GitHub, "down");
            for fresh in [true, false] {
                let offer = check_with_book(&hosts, &book("9.0.0", ZIP, fresh)).unwrap().unwrap();
                assert_eq!((offer.version.as_str(), &offer.sha256, offer.size), ("9.0.0", &sha256(ZIP), Some(100)), "{how}");
                let sources = [Source::Address(NEW.to_owned()), Source::Host(Host::Forge), Source::Host(Host::GitHub)];
                assert_eq!((offer.sources.as_slice(), offer.addresses()), (sources.as_slice(), vec![NEW.to_owned()]));
            }
            // Nothing newer: two places say so now, and it is an answer; the last book is none.
            assert!(check_with_book(&hosts, &book(CURRENT_VERSION, ZIP, true)).unwrap().is_none());
            let error = check_with_book(&hosts, &book(CURRENT_VERSION, ZIP, false)).unwrap_err();
            assert_eq!(no_answer(&error), Some(NoRelease::Unreachable));
            assert!(check_with_book(&hosts, &Known::default()).is_err());
        }
    }

    /// The offer, and the lines of the log.
    fn decided(fetch: &Table, book: &Known) -> (Option<(String, String)>, String) {
        let lines = std::cell::RefCell::new(Vec::new());
        let sides = Sides::ask(fetch, book);
        let offer = decide(fetch, &sides, CURRENT_VERSION, book, &|line| lines.borrow_mut().push(line.to_owned())).unwrap();
        (offer.map(|offer| (offer.version, offer.sha256)), lines.into_inner().join("\n"))
    }

    /// Agreed on now, the book decides, whatever the forge and GitHub answer: another file, an older version, one of them
    /// alone with a newer one.
    #[test]
    fn the_address_book_decides_over_the_places_of_releases() {
        let ours = Some(("9.0.0".to_owned(), sha256(ZIP)));
        let agreed = book("9.0.0", ZIP, true);
        let publish = |forge: (&str, &[u8]), github: (&str, &[u8])| {
            Table::new().publishes(Host::Forge, forge.0, forge.1).publishes(Host::GitHub, github.0, github.1)
        };
        for hosts in [
            publish(("9.0.0", EVIL), ("9.0.0", EVIL)),
            publish(("9.0.0", ZIP), ("9.0.0", EVIL)),
            publish((CURRENT_VERSION, ZIP), (CURRENT_VERSION, ZIP)),
            // The forge taken over: a newer version, that GitHub does not have, or has with another file.
            publish(("9.9.9", EVIL), ("9.0.0", ZIP)),
            publish(("9.9.9", EVIL), ("9.9.9", ZIP)),
            // The same, GitHub out: the forge would decide alone without the book.
            publish(("9.9.9", EVIL), ("9.0.0", ZIP)).without(Host::GitHub, "down"),
        ] {
            let (offer, log) = decided(&hosts, &agreed);
            assert_eq!(offer, ours, "{log}");
            assert!(log.ends_with("The address book decides: v9.0.0"), "{log}");
        }
        // Nothing newer than this launcher in the book, and a forge alone that says otherwise.
        let hosts = publish(("9.9.9", EVIL), (CURRENT_VERSION, ZIP));
        let (offer, log) = decided(&hosts, &book(CURRENT_VERSION, ZIP, true));
        assert_eq!(offer, None);
        assert!(log.ends_with("The address book decides: nothing newer"), "{log}");
    }

    /// A book forgotten at a release: both places of releases have the newer version, with the same file. It is taken, and
    /// nobody goes back to the book's older one.
    #[test]
    fn a_book_forgotten_at_a_release_holds_nobody_back() {
        for fresh in [true, false] {
            let hosts = Table::new().publishes(Host::Forge, "9.1.0", ZIP).publishes(Host::GitHub, "9.1.0", ZIP);
            for old in [CURRENT_VERSION, "9.0.0", "1.0.0"] {
                let (offer, log) = decided(&hosts, &book(old, EVIL, fresh));
                assert_eq!(offer, Some(("9.1.0".to_owned(), sha256(ZIP))), "{log}");
                let way = if fresh { "newer than the address book, and both places of releases have it" } else { "the places of releases decide" };
                assert!(log.contains(way), "{log}");
            }
        }
    }

    /// A repair of a version is offered as any version is, by the places of releases (its tag has the letter) and by the book.
    #[test]
    fn a_version_with_a_letter_is_offered_as_any_other() {
        let both = Table::new().publishes(Host::Forge, "9.0.602", ZIP).publishes(Host::GitHub, "9.0.602", ZIP);
        let wanted = Some(("9.0.602".to_owned(), sha256(ZIP)));
        for known in [Known::default(), book("9.0.6", EVIL, false), book("9.0.6", EVIL, true), book("9.0.602", ZIP, true)] {
            let (offer, log) = decided(&both, &known);
            assert_eq!(offer, wanted, "{log}");
        }
        // The next version goes over it.
        assert_eq!(decided(&both, &book("9.0.7", EVIL, true)).0, Some(("9.0.7".to_owned(), sha256(EVIL))));
    }

    /// No agreement now: the places of releases decide as they did before the book, one alone if the other is silent; the
    /// last book still holds where they do not go beyond it.
    #[test]
    fn without_an_agreement_the_places_of_releases_decide() {
        let alone = |version: &str| Table::new().publishes(Host::GitHub, version, ZIP).without(Host::Forge, "down");
        for last in [Known::default(), book(CURRENT_VERSION, EVIL, false), book("9.0.0", EVIL, false)] {
            let (offer, log) = decided(&alone("9.1.0"), &last);
            assert_eq!(offer, Some(("9.1.0".to_owned(), sha256(ZIP))));
            assert!(log.ends_with("No address book agreed on now: the places of releases decide, v9.1.0"), "{log}");
        }
        // The last book's own version, or an older one there: the file is the book's.
        for theirs in ["9.0.0", CURRENT_VERSION] {
            let (offer, log) = decided(&alone(theirs), &book("9.0.0", EVIL, false));
            assert_eq!(offer, Some(("9.0.0".to_owned(), sha256(EVIL))));
            assert!(log.ends_with("No address book agreed on now: the last one decides, v9.0.0"), "{log}");
        }
        assert_eq!(decided(&alone(CURRENT_VERSION), &Known::default()).0, None);
    }

    /// A launcher that has a key: what the forge and GitHub announce together is not offered, whatever it is.
    #[test]
    fn with_a_key_the_places_of_releases_decide_nothing() {
        let signed = |mut book: Known| {
            book.signed_only = true;
            book
        };
        let both = Table::new().publishes(Host::Forge, "9.9.9", EVIL).publishes(Host::GitHub, "9.9.9", EVIL);
        for (book, offered) in [
            (Known::default(), None),
            (book(CURRENT_VERSION, ZIP, true), None),
            (book("9.0.0", ZIP, true), Some("9.0.0")),
            (book("9.0.0", ZIP, false), Some("9.0.0")),
        ] {
            let (offer, log) = decided(&both, &signed(book.clone()));
            assert_eq!(offer, offered.map(|version| (version.to_owned(), sha256(ZIP))));
            assert!(log.contains("v9.9.9: announced, and in no signed address book: not offered"), "{log}");
            // The standalone launcher, whose own version they give another file, and a zip given by hand.
            let own = find_own(&both, "9.9.9", &signed(book.clone()), &|_| {});
            assert!(own.unwrap().is_none());
            assert_eq!(origin_of(&both, "9.9.9", &sha256(EVIL), &signed(book), &|_| {}), Origin::Unknown);
        }
        let (version, _, official) = OLDER[0];
        assert_eq!(origin_of(&both, version, official, &signed(Known::default()), &|_| {}), Origin::Official);
        assert_eq!(origin_of(&both, version, &sha256(EVIL), &signed(Known::default()), &|_| {}), Origin::Another);
        // Nobody reached: said, and not taken for "up to date".
        let nobody = Table::new();
        let sides = Sides::ask(&nobody, &Known::default());
        let silent = decide(&nobody, &sides, CURRENT_VERSION, &signed(Known::default()), &|_| {});
        assert!(no_answer(&silent.unwrap_err()).is_some());
    }

    /// A first start, on an empty folder, the forge and GitHub both dead: the other places are enough to find the version, and
    /// to download and install it, for an update as for the standalone launcher.
    #[test]
    fn a_first_start_without_the_forge_nor_github_finds_mandy() {
        let zip = {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            for name in ["leonida.exe", "mandy-launcher.exe"] {
                zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(format!("new {name}").as_bytes()).unwrap();
            }
            zip.finish().unwrap().into_inner()
        };
        let base = tempfile::tempdir().unwrap();
        assert!(fs::read_dir(base.path()).unwrap().next().is_none());
        let known = address_book::tests::first_start(base.path(), "9.0.0", &sha256(&zip), NEW);
        assert!(known.fresh);

        let mut dead = Table::new().without(Host::Forge, "down").without(Host::GitHub, "down").with(NEW, &zip);
        dead.known = vec![NEW.to_owned()];
        let update = check_with_book(&dead, &known).unwrap().unwrap();
        let own = selfinstall::resolve_release(&dead, CURRENT_VERSION, &known, &|_| {}).unwrap();
        for offer in [update, own.offer] {
            assert_eq!((offer.version.as_str(), &offer.sources[0]), ("9.0.0", &Source::Address(NEW.to_owned())));
            let dir = tempfile::tempdir().unwrap();
            let temp = download_verified_zip_with(&dead, &offer, Some(dir.path()), &|_, _, _, _| {}).unwrap();
            apply_archive(temp.reopen().unwrap(), dir.path()).unwrap();
            assert_eq!(fs::read_to_string(dir.path().join("mandy-launcher.exe")).unwrap(), "new mandy-launcher.exe");
        }
        // With one other place alone, there is nothing to go by.
        let empty = tempfile::tempdir().unwrap();
        assert!(address_book::tests::one_place_alone(empty.path(), "9.0.0", &sha256(&zip), NEW).book().is_none());
    }

    /// The book's address is opened by a client that was given it, and followed on its own host only.
    #[test]
    fn an_address_of_the_book_is_opened_only_when_it_is_known() {
        let client = || HttpFetch::new(http_client(Duration::from_secs(1)).unwrap(), &Known::default());
        assert!(client().ensure_known(NEW).is_err());
        let known = client().with(vec![NEW.to_owned()]);
        assert!(known.ensure_known(NEW).is_ok());
        for other in ["https://new.example/other.zip", "http://new.example/mandy-win64.zip", "https://new.example.evil.example/mandy-win64.zip"] {
            assert!(known.ensure_known(other).is_err(), "{other}");
        }
        assert!(may_redirect(NEW, 1, "https://new.example/files/mandy-win64.zip").is_ok());
        for elsewhere in ["https://evil.example/mandy-win64.zip", "http://new.example/mandy-win64.zip", "https://new.example:81/a.zip"] {
            assert!(may_redirect(NEW, 1, elsewhere).is_err(), "{elsewhere}");
        }
    }

    fn book_without(gone: &[&str], version: &str, zip: &[u8]) -> Known {
        address_book::tests::known_without(gone, version, &sha256(zip), &[NEW], true)
    }

    /// The forge taken over: it answers, with a version of its own or the same one with another file. It is not asked, and
    /// has no part in what is decided.
    #[test]
    fn a_forge_that_is_gone_is_not_asked() {
        for theirs in ["9.9.9", "9.0.0"] {
            let hosts = || Table::new().publishes(Host::Forge, theirs, EVIL).publishes(Host::GitHub, "9.0.0", ZIP);
            // The last book, no agreement now: GitHub decides alone.
            let mut book = book_without(&["forge.example"], CURRENT_VERSION, ZIP);
            book.fresh = false;
            let fake = hosts();
            let offer = check_with_book(&fake, &book).unwrap().unwrap();
            assert_eq!((offer.version.as_str(), &offer.sha256, offer.sources), ("9.0.0", &sha256(ZIP), vec![Source::Host(Host::GitHub)]));
            assert!(!fake.asked.borrow().iter().any(|url| url.starts_with(FORGE)), "{:?}", fake.asked.borrow());

            // Said during this very launch, the forge having answered already: its word is taken back.
            let fake = hosts();
            let check = LaunchCheck::new();
            let said = book.clone();
            let offer = check.check(&fake, &Known::default(), move || said, &|_| {}).unwrap().offer.unwrap();
            assert_eq!((offer.sha256, offer.sources), (sha256(ZIP), vec![Source::Host(Host::GitHub)]));
            // At the next one it is not asked at all.
            let (fake, said) = (hosts(), book.clone());
            LaunchCheck::new().check(&fake, &book, move || said, &|_| {}).unwrap();
            assert!(!fake.asked.borrow().iter().any(|url| url.starts_with(FORGE)));
        }
    }

    /// The forge and GitHub both gone, and both lying: the book alone decides, the zip is downloaded from its address and
    /// goes in whole, and a zip given by hand is still compared with it.
    #[test]
    fn with_both_hosts_gone_the_book_alone_updates() {
        const OTHER: &str = "https://old.example/mandy-win64.zip";
        let zip = {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            for name in ["leonida.exe", "mandy-launcher.exe"] {
                zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(format!("new {name}").as_bytes()).unwrap();
            }
            zip.finish().unwrap().into_inner()
        };
        let gone = ["forge.example", "github.com", "old.example"];
        let book = address_book::tests::known_without(&gone, "9.0.0", &sha256(&zip), &[OTHER, NEW], false);
        let mut fake = Table::new().publishes(Host::Forge, "9.9.9", EVIL).publishes(Host::GitHub, "9.9.9", EVIL).with(NEW, &zip);
        fake.known = vec![NEW.to_owned()];
        let offer = check_with_book(&fake, &book).unwrap().unwrap();
        assert_eq!((offer.version.as_str(), &offer.sources), ("9.0.0", &vec![Source::Address(NEW.to_owned())]));

        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("leonida.exe"), "old").unwrap();
        fs::write(dir.path().join("mandy-launcher.exe"), "old").unwrap();
        let temp = download_verified_zip_with(&fake, &offer, Some(dir.path()), &|_, _, _, _| {}).unwrap();
        apply_archive(temp.reopen().unwrap(), dir.path()).unwrap();
        for name in ["leonida.exe", "mandy-launcher.exe"] {
            assert_eq!(fs::read_to_string(dir.path().join(name)).unwrap(), format!("new {name}"));
        }

        assert_eq!(origin_of(&fake, "9.0.0", &sha256(&zip), &book, &|_| {}), Origin::Official);
        assert_eq!(origin_of(&fake, "9.0.0", &sha256(EVIL), &book, &|_| {}), Origin::Another);
        // What the lost hosts have is no longer the official file.
        assert_eq!(origin_of(&fake, "9.9.9", &sha256(EVIL), &book, &|_| {}), Origin::Unknown);
        assert_eq!(*fake.asked.borrow(), [NEW], "nothing is asked of a host that is gone");
        // Nor could it be.
        let client = HttpFetch::new(http_client(Duration::from_secs(1)).unwrap(), &book);
        for url in [api(Host::Forge), api(Host::GitHub), Host::GitHub.file("9.9.9", ASSET_NAME)] {
            assert!(client.ensure_known(&url).unwrap_err().to_string().contains("no longer Mandy's"), "{url}");
        }
    }

    /// A zip given by hand: what the hosts say of it, else the book, else nobody knows.
    #[test]
    fn a_zip_given_by_hand_is_compared_with_what_mandy_published() {
        let both = Table::new().publishes(Host::Forge, "9.0.0", ZIP).publishes(Host::GitHub, "9.0.0", ZIP);
        let differ = Table::new().publishes(Host::Forge, "9.0.0", ZIP).publishes(Host::GitHub, "9.0.0", EVIL);
        let nobody = Table::new().without(Host::Forge, "down").without(Host::GitHub, "down");
        let (none, known) = (Known::default(), book("9.0.0", ZIP, false));
        for (hosts, book, version, zip, origin) in [
            (&both, &none, "9.0.0", ZIP, Origin::Official),
            (&both, &none, "9.0.0", EVIL, Origin::Another),
            (&both, &none, "8.0.0", ZIP, Origin::Unknown),
            (&differ, &none, "9.0.0", ZIP, Origin::Another),
            (&nobody, &none, "9.0.0", ZIP, Origin::Unknown),
            (&nobody, &known, "9.0.0", ZIP, Origin::Official),
            (&nobody, &known, "9.0.0", EVIL, Origin::Another),
            (&nobody, &known, "9.1.0", EVIL, Origin::Unknown),
        ] {
            assert_eq!(origin_of(hosts, version, &sha256(zip), book, &|_| {}), origin, "{version} {origin:?}");
        }
    }

    /// Only the versions a host still has are shown, with the file that is known here.
    #[test]
    fn the_versions_to_go_back_to_are_those_a_host_still_has() {
        let (zip, nobody) = (sha256(ZIP), Known::default());
        let older = [("9.0.0", "2026-01-02", zip.as_str()), ("8.0.0", "2026-01-01", zip.as_str())];
        let nine = [Older { version: "9.0.0", date: "2026-01-02" }];
        let there = |hosts: &Table| still_there(hosts, &nobody, &older, &|_| {});
        let one = Table::new().publishes(Host::Forge, "9.0.0", ZIP).publishes(Host::GitHub, "9.0.0", ZIP);
        assert_eq!(there(&one).unwrap(), nine);
        assert_eq!(there(&Table::new().without(Host::Forge, "down").publishes(Host::GitHub, "9.0.0", ZIP)).unwrap(), nine);
        let other = Table::new().publishes(Host::Forge, "9.0.0", EVIL).publishes(Host::GitHub, "9.0.0", EVIL);
        assert!(there(&other).unwrap().is_empty());
        let nobody_answers = Table::new().without(Host::Forge, "down").without(Host::GitHub, "down");
        assert!(is_unreachable(&there(&nobody_answers).unwrap_err()) || no_answer(&there(&nobody_answers).unwrap_err()).is_some());
    }

    #[test]
    fn linux_goes_back_to_no_version_from_before_its_first() {
        assert_eq!(older_here(false), OLDER);
        let of_linux = older_here(true);
        assert!(of_linux.iter().all(|(version, ..)| *version == FIRST_FOR_LINUX || is_newer(FIRST_FOR_LINUX, version)), "{of_linux:?}");
        // All the others are there, that first one too once it is an older one.
        assert_eq!(OLDER.len() - of_linux.len(), OLDER.iter().filter(|(version, ..)| ["2.2.1", "2.2.0"].contains(version)).count());
    }

    /// Going back: an older version, and that very file, whatever the hosts have or say.
    #[test]
    fn the_version_to_go_back_to_is_an_older_one_and_its_own_file() {
        let versions = OLDER.iter().map(|(version, ..)| *version).chain(["2.1.4"]).collect::<Vec<_>>();
        assert!(is_newer(versions[0], CURRENT_VERSION), "OLDER is to begin with the version before this one");
        assert!(versions.windows(2).all(|pair| is_newer(pair[1], pair[0])), "newest first, none before 2.2.0: {versions:?}");
        for (version, date, sha256) in OLDER {
            assert_eq!(sha256_of(sha256).as_deref(), Some(*sha256), "{version}");
            assert!(date.len() == 10 && date.split('-').all(|part| part.parse::<u32>().is_ok()), "{date}");
        }
        let nobody = Known::default();
        let got = |hosts: &Table| {
            let offer = offer_of(&Sides::ask(hosts, &nobody), ("9.0.0", &sha256(ZIP)));
            let temp = download_verified_zip_with(hosts, &offer, None, &|_, _, _, _| {})?;
            Ok::<_, anyhow::Error>(fs::read(temp.path())?)
        };
        for (hosts, there) in [
            (Table::new().publishes(Host::Forge, "9.0.0", ZIP).publishes(Host::GitHub, "9.0.0", ZIP), true),
            // One host is down, or has another file: the other one is enough.
            (Table::new().without(Host::Forge, "down").publishes(Host::GitHub, "9.0.0", ZIP), true),
            (Table::new().publishes(Host::Forge, "9.0.0", EVIL).publishes(Host::GitHub, "9.0.0", ZIP), true),
            // Both agree on another file: it is not taken.
            (Table::new().publishes(Host::Forge, "9.0.0", EVIL).publishes(Host::GitHub, "9.0.0", EVIL), false),
        ] {
            match got(&hosts) {
                Ok(bytes) => assert!(there && bytes == ZIP),
                Err(error) => assert!(!there, "{error:#}"),
            }
        }
    }

    /// The version of a zip is the one its launcher shows.
    #[cfg(windows)]
    #[test]
    fn the_version_of_a_zip_is_its_launchers() {
        let program = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("cmd.exe");
        let release = |launcher: Option<Vec<u8>>| ReleaseFiles { entries: vec![(GAME_RUNTIME.into(), vec![1])], launcher };
        let version = release_version(&release(Some(fs::read(&program).unwrap()))).unwrap();
        // (Windows gives its own programs another number in its folder than in a copy.)
        assert_eq!(version.split('.').filter(|part| part.parse::<u32>().is_ok()).count(), 3, "{version}");
        assert!(release_version(&release(None)).is_err());
    }

    /// A launcher built from the public source alone, without MANDY_BOOK_PLACES: nothing to ask, said plainly, and nothing
    /// that fails. `cargo test --features real-places built_without_the_list`, that variable not being set.
    #[cfg(feature = "real-places")]
    #[test]
    fn built_without_the_list_it_asks_nothing() {
        let base = tempfile::tempdir().unwrap();
        if !address_book::nowhere(base.path()) {
            println!("this build has the list");
            return;
        }
        let error = format!("{:#}", check(base.path()).unwrap_err());
        assert!(error.starts_with("[no-places] This launcher was built without the addresses of Mandy"), "{error}");
        assert!(crate::message::current(base.path()).unwrap().is_none());
        assert_eq!(address_book::addresses(base.path(), "x").len(), 0);
        assert!(!address_book::current(base.path(), &|line| panic!("{line}")).fresh);
        let nobody = Known::default();
        assert_eq!((nobody.shown().len(), nobody.repositories().len()), (0, 0));
        for host in Host::BOTH {
            assert!(host.repository().is_none() && host.latest_api().is_none() && !host.allows(&host.file("2.0.0", ASSET_NAME)));
        }
        // No request at all, not even a failed one.
        let fake = Table::new();
        assert!(check_with(&fake, &Sides::ask(&fake, &nobody), &nobody, &|_| {}).is_err());
        assert_eq!(origin_of(&fake, "9.0.0", &sha256(ZIP), &nobody, &|_| {}), Origin::Unknown);
        assert!(selfinstall::resolve_release(&fake, "9.0.0", &nobody, &|_| {}).is_err());
        assert!(fake.asked.borrow().is_empty());
        // A book kept from another build is enough to go on.
        address_book::tests::first_start(base.path(), "9.0.0", &sha256(ZIP), NEW);
        assert!(!address_book::nowhere(base.path()));
    }

    /// What the launcher says of a real zip, asked of the real hosts: the file MANDY_ZIP names.
    #[test]
    #[ignore = "needs MANDY_ZIP, a mandy-win64.zip, and the Internet"]
    fn look_at_a_real_zip() {
        let base = tempfile::tempdir().unwrap();
        let given = look_at_zip(base.path(), Path::new(&std::env::var("MANDY_ZIP").expect("set MANDY_ZIP"))).unwrap();
        println!("v{}: {:?}, older: {}", given.version, given.origin, given.older);
        println!("{}", fs::read_to_string(base.path().join("logs").join("launcher.log")).unwrap_or_default());
    }

    /// A file that is no zip of Mandy is said so, and is never the one to install.
    #[test]
    fn a_file_that_is_not_mandys_is_not_looked_at_further() {
        let dir = tempfile::tempdir().unwrap();
        let zip_of = |names: &[&str]| {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            for name in names {
                zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(b"not a program").unwrap();
            }
            zip.finish().unwrap().into_inner()
        };
        let all = zip_of(&["leonida.exe", "mandy-launcher.exe"]);
        for (at, bytes) in
            [b"hello".to_vec(), zip_of(&["readme.txt"]), zip_of(&["leonida.exe"]), zip_of(&["mandy-launcher.exe"]), all].iter().enumerate()
        {
            let path = dir.path().join(format!("{at}.zip"));
            fs::write(&path, bytes).unwrap();
            let error = format!("{:#}", look_at_zip(dir.path(), &path).unwrap_err());
            assert!(error.starts_with("[not-mandy] "), "{at}: {error}");
        }
    }

    #[test]
    fn github_still_has_a_say_when_its_api_is_out() {
        for (how, forge, github) in [("same", ZIP, Some(ZIP)), ("another", EVIL, Some(ZIP)), ("missing", EVIL, None), ("gone", ZIP, None)] {
            for down in [false, true] {
                let mut fake = Table::new().publishes(Host::Forge, "9.0.0", forge).publishes(Host::GitHub, CURRENT_VERSION, ZIP);
                if let Some(zip) = github {
                    fake = fake.publishes(Host::GitHub, "9.0.0", zip);
                }
                if how == "gone" {
                    fake = fake.without(Host::GitHub, "gone");
                }
                if down { &mut fake.down } else { &mut fake.limited }.push(GITHUB_API.to_owned());
                match how {
                    "same" | "gone" => assert_offer(&fake, "9.0.0", ZIP, Host::Forge),
                    "another" => assert_refused(&fake),
                    _ => assert_no_update(&fake, "v9.0.0: git.forge.example has it"),
                }
            }
        }
    }

    /// GitHub's files cannot be read while its API answers: the SHA-256 its API gives stands for its SHA256SUMS.txt. A
    /// version its API does not announce is not taken for one GitHub has.
    #[test]
    fn githubs_api_has_a_say_when_its_files_cannot_be_read() {
        let github = |tag: &str, digest: Option<&[u8]>| {
            let json = release_json(tag, digest.map(|zip| format!("sha256:{}", sha256(zip))));
            let mut fake = Table::new().publishes(Host::Forge, "9.0.0", ZIP).with(&api(Host::GitHub), &json);
            fake.down.push(GITHUB_FILES.to_owned());
            fake
        };
        assert_offer(&github("v9.0.0", Some(ZIP)), "9.0.0", ZIP, Host::Forge);
        assert_refused(&github("v9.0.0", Some(EVIL)));
        assert_offer(&github("v9.0.0", None), "9.0.0", ZIP, Host::Forge);
        assert_no_update(&github(&format!("v{CURRENT_VERSION}"), Some(ZIP)), "v9.0.0: ");
        // The forge's API gives none: its checksums unreadable, GitHub is enough for a version both announce.
        let mut fake = Table::new().publishes(Host::Forge, "9.0.0", ZIP).publishes(Host::GitHub, "9.0.0", ZIP);
        fake.broken.push(Host::Forge.file("9.0.0", CHECKSUMS_NAME));
        assert_offer(&fake, "9.0.0", ZIP, Host::GitHub);
    }

    /// A tag that is not `v` and three numbers is no version, and never part of an address; its host still answers.
    #[test]
    fn a_release_that_is_not_a_version_is_never_offered() {
        for tag in ["9.0.0", "V9.0.0", "v9", "v9.0.0-rc.1", "textures", "v9.0.0/../../x", "", "v9.0.0 "] {
            for odd in Host::BOTH {
                let fake = Table::new().publishes(other(odd), "9.0.0", ZIP).with(&api(odd), &release_json(tag, None));
                assert_no_update(&fake, "v9.0.0: ");
                assert_offer(&fake.has(odd, "9.0.0", ZIP), "9.0.0", ZIP, Host::Forge);
            }
            // On both hosts, with files under that very name: nothing to ask for.
            let mut fake = Table::new();
            for host in Host::BOTH {
                fake = fake.has(host, tag.trim_start_matches('v'), ZIP).with(&api(host), &release_json(tag, None));
                assert!(matches!(Latest::ask(&fake, host, &Known::default()), Latest::NoVersion), "{tag}");
            }
            assert!(check_through(&fake).0.unwrap().is_none(), "{tag}");
        }
    }

    /// One launch asks each host once: the start's check, a click and the install share the answer. A check that failed
    /// is made again.
    #[test]
    fn one_launch_asks_each_host_once() {
        let both = || Table::new().publishes(Host::Forge, "9.0.0", ZIP).publishes(Host::GitHub, "9.0.0", ZIP);
        let silent = |_: &str| {};
        // With both hosts, with either one out, and with nothing newer.
        for fake in [
            both(),
            both().without(Host::GitHub, "403"),
            both().without(Host::GitHub, "down"),
            both().without(Host::Forge, "down"),
            both().publishes(Host::Forge, CURRENT_VERSION, ZIP).publishes(Host::GitHub, CURRENT_VERSION, ZIP),
        ] {
            let check = LaunchCheck::new();
            for _ in 0..3 {
                check.check(&fake, &Known::default(), Known::default, &silent).unwrap();
            }
            for url in fake.asked.borrow().iter() {
                assert_eq!(fake.times(url), 1, "{url}");
            }
        }
        // An install that failed: asked again (the release may have been replaced).
        let (fake, check) = (both(), LaunchCheck::new());
        check.check(&fake, &Known::default(), Known::default, &silent).unwrap();
        check.forget_release();
        check.check(&fake, &Known::default(), Known::default, &silent).unwrap();
        assert_eq!((fake.times(&api(Host::Forge)), fake.times(&api(Host::GitHub))), (2, 2));

        let (mut fake, check) = (both().without(Host::Forge, "down").without(Host::GitHub, "down"), LaunchCheck::new());
        assert!(check.check(&fake, &Known::default(), Known::default, &silent).is_err());
        fake.down.clear();
        assert!(check.check(&fake, &Known::default(), Known::default, &silent).unwrap().offer.is_some(), "back on line: a click checks again");
    }

    /// A launcher that stayed open since before a release: it said "up to date" until it was started again.
    #[test]
    fn a_launcher_left_open_finds_a_release_that_comes_out() {
        let check = LaunchCheck::new();
        let none = Table::new().publishes(Host::Forge, CURRENT_VERSION, ZIP).publishes(Host::GitHub, CURRENT_VERSION, ZIP);
        let new = Table::new().publishes(Host::Forge, "99.0.0", ZIP).publishes(Host::GitHub, "99.0.0", ZIP);
        let ask = |fake: &Table| check.check(fake, &Known::default(), Known::default, &|_| {}).unwrap().offer;
        assert!(ask(&none).is_none());
        assert!(ask(&new).is_none(), "asked a moment ago");
        let Some(before) = Instant::now().checked_sub(NOTHING_NEWER_HOLD) else { return };
        check.0.lock().unwrap().checked.as_mut().unwrap().0 = before;
        assert_eq!(ask(&new).unwrap().version, "99.0.0");
        check.0.lock().unwrap().checked.as_mut().unwrap().0 = before;
        assert!(ask(&none).is_some(), "an update that was found stays on offer");
    }

    /// GitHub's API is left alone for a while after a refusal, and the forge goes on being asked meanwhile.
    #[test]
    fn a_refusal_of_github_is_kept_and_does_not_hold_the_forge() {
        let (forge, github) = (api(Host::Forge), api(Host::GitHub));
        let mut fake = Table::new().publishes(Host::Forge, "9.0.0", ZIP).publishes(Host::GitHub, "9.0.0", ZIP);
        fake.limited.push(GITHUB_API.to_owned());
        fake.down.push(FORGE.to_owned());
        let check = LaunchCheck::new();
        for _ in 0..3 {
            let error = format!("{:#}", check.check(&fake, &Known::default(), Known::default, &|_| {}).unwrap_err());
            assert!(error.starts_with("[rate-limited] ") && error.contains("Try again later"), "{error}");
        }
        assert_eq!((fake.times(&forge), fake.times(&github)), (3, 1), "GitHub's API is left alone after a refusal");
        // The forge is back: its update is offered, GitHub's files agreeing.
        fake.down.clear();
        assert_eq!(check.check(&fake, &Known::default(), Known::default, &|_| {}).unwrap().offer.unwrap().sources, Host::BOTH.map(Source::Host));
        check.forget_release();
        assert_eq!(fake.times(&github), 1);
        // The hold is over.
        check.0.lock().unwrap().refused = None;
        fake.limited.clear();
        check.check(&fake, &Known::default(), Known::default, &|_| {}).unwrap();
        assert_eq!(fake.times(&github), 2);
    }

    /// The codes the front end knows (`src/lib/state/releaseError.ts`) are the ones sent, and no other.
    #[cfg(windows)]
    #[test]
    fn the_front_end_knows_the_codes_of_the_failures() {
        let front = include_str!("../../src/lib/state/releaseError.ts");
        let all = [NoRelease::Unreachable, NoRelease::RateLimited, NoRelease::FilesDiffer, NoRelease::NotAvailable, NoRelease::NoPlaces];
        for why in all {
            assert!(why.to_string().starts_with(&format!("[{}] ", why.code())));
            assert!(front.contains(&format!("case '{}':", why.code())), "{}", why.code());
        }
        let files = [112, 32, 5].map(|n| replace::code(&std::io::Error::from_raw_os_error(n)).trim_matches(['[', ']', ' ']));
        for code in files.into_iter().chain([GAME_RUNNING, NOT_MANDY, "mac-place", "mac-kept"]) {
            assert!(front.contains(&format!("case '{code}':")), "{code}");
        }
        assert_eq!(front.matches("case '").count(), all.len() + 7);
    }

    /// A repository taken down (HTTP 451) or gone is not one that cannot be reached, nor one that refuses for now.
    #[test]
    fn what_an_http_status_says() {
        let said = |status: u16| {
            status_error(status, "https://x/y", "x".to_owned()).map(|error| {
                assert!(format!("{error:#}").contains(&format!("HTTP {status}")), "{error:#}");
                (is_not_found(&error), is_rate_limited(&error), is_unreachable(&error))
            })
        };
        assert_eq!((said(200), said(206)), (None, None));
        for (statuses, expected) in [
            ([404, 410, 451].as_slice(), (true, false, false)),
            (&[403, 429], (false, true, false)),
            (&[500, 502, 503, 504], (false, false, true)),
            (&[304, 400, 401], (false, false, false)),
        ] {
            for &status in statuses {
                assert_eq!(said(status), Some(expected), "HTTP {status}");
            }
        }
    }

    /// A body cut in the middle (a timeout while it is read) is a host that cannot be reached; a 404 never is.
    #[test]
    fn what_counts_as_unreachable() {
        let cut: Result<()> = Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out")).context("Reading x");
        assert!(is_unreachable(&cut.unwrap_err().context("Checking GitHub")));
        let down = anyhow!("refused").context(Unreachable("h".to_owned())).context("Connecting to x");
        assert!(is_unreachable(&down.context("Checking")));
        let gone: anyhow::Error = NotFound("x".to_owned()).into();
        assert!(!is_unreachable(&gone.context("Checking")));
        assert!(!is_unreachable(&anyhow!("Parsing the release metadata")));
    }

    /// The check, then the download: the zip's bytes (or the error) and the lines that say where it came from.
    fn update_through(fetch: &Table) -> (Result<Vec<u8>>, Vec<String>) {
        update_through_with(fetch, FIRST_HOST_STALL)
    }

    fn update_through_with(fetch: &Table, stall: Stall) -> (Result<Vec<u8>>, Vec<String>) {
        let offer = check_through(fetch).0.unwrap().expect("an update");
        let lines = std::cell::RefCell::new(Vec::new());
        let progress = |stage: &str, message: String, _: u64, _: Option<u64>| {
            if stage == SOURCE_STAGE {
                lines.borrow_mut().push(message);
            }
        };
        let result = download_verified_zip_tuned(fetch, &offer, None, &progress, stall).map(|mut temp| {
            let mut bytes = Vec::new();
            temp.read_to_end(&mut bytes).unwrap();
            bytes
        });
        (result, lines.into_inner())
    }

    fn zip_at(host: Host) -> String {
        host.file("9.0.0", ASSET_NAME)
    }

    /// Both hosts have the release: its zip comes from the forge, GitHub's is not asked for, and the log says so.
    #[test]
    fn the_zip_comes_from_the_forge() {
        let fake = Table::new().publishes(Host::Forge, "9.0.0", ZIP).publishes(Host::GitHub, "9.0.0", ZIP);
        let (bytes, lines) = update_through(&fake);
        assert_eq!(bytes.unwrap(), ZIP);
        assert_eq!((fake.times(&zip_at(Host::Forge)), fake.times(&zip_at(Host::GitHub))), (1, 0));
        assert_eq!(lines, ["mandy-win64.zip of v9.0.0 from git.forge.example, SHA-256 checked"]);
    }

    /// The first host's zip is missing, cannot be reached (a timeout, an HTTP 5xx), is refused, is cut halfway or is
    /// another file: the zip comes from the other host, checked the same. The first one is the forge, or GitHub when the
    /// forge did not answer the check.
    #[test]
    fn the_zip_comes_from_the_other_host_when_the_first_fails() {
        for first in Host::BOTH {
            let second = other(first);
            for failure in ["missing", "down", "503", "403", "cut", "another"] {
                let mut fake = Table::new().publishes(Host::Forge, "9.0.0", ZIP).publishes(Host::GitHub, "9.0.0", ZIP);
                if first == Host::GitHub {
                    fake.down.push(api(Host::Forge));
                }
                let zip = zip_at(first);
                match failure {
                    "missing" => drop(fake.answers.remove(&zip)),
                    "down" => fake.down.push(zip),
                    "503" => fake.broken.push(zip),
                    "403" => fake.limited.push(zip),
                    "cut" => fake.cut.push(zip),
                    _ => fake = fake.with(&zip, EVIL),
                }
                let (bytes, lines) = update_through(&fake);
                assert_eq!(bytes.unwrap(), ZIP, "{failure}");
                assert_eq!((fake.times(&zip_at(first)), fake.times(&zip_at(second))), (1, 1), "{failure}");
                assert_eq!(lines.len(), 2, "{failure}: {lines:?}");
                assert!(lines[0].starts_with(&format!("{} did not give mandy-win64.zip (", first.name())), "{lines:?}");
                assert!(lines[0].ends_with(&format!("): downloading it from {} instead", second.name())), "{lines:?}");
                assert_eq!(lines[1], format!("mandy-win64.zip of v9.0.0 from {}, SHA-256 checked", second.name()));
            }
        }
    }

    /// A zip that is not the one the checksums name is refused wherever it comes from. When no host can be reached any
    /// more, the front end has a sentence for it.
    #[test]
    fn a_zip_with_another_sum_is_refused() {
        let both = || Table::new().publishes(Host::Forge, "9.0.0", ZIP).publishes(Host::GitHub, "9.0.0", ZIP);
        let fake = both().with(&zip_at(Host::Forge), EVIL).with(&zip_at(Host::GitHub), b"a damaged zip");
        let error = update_through(&fake).0.unwrap_err().to_string();
        for host in Host::BOTH {
            assert!(error.contains(&format!("SHA-256 mismatch for mandy-win64.zip from {}", host.name())), "{error}");
            assert_eq!(fake.times(&zip_at(host)), 1);
        }
        // GitHub did not answer the check and gives another zip when the forge's download fails: refused all the same.
        let mut fake = both().publishes(Host::GitHub, "9.0.0", EVIL);
        fake.down.extend([GITHUB_API.to_owned(), Host::GitHub.file("9.0.0", CHECKSUMS_NAME), zip_at(Host::Forge)]);
        let error = update_through(&fake).0.unwrap_err().to_string();
        assert!(error.contains("SHA-256 mismatch for mandy-win64.zip from GitHub"), "{error}");

        let mut fake = both();
        fake.down.extend([zip_at(Host::Forge), zip_at(Host::GitHub)]);
        let error = format!("{:#}", update_through(&fake).0.unwrap_err());
        assert!(error.starts_with("[unreachable] "), "{error}");
    }

    /// The forge sends the zip too slowly (under the rate for a whole window): it is given up and the zip comes from
    /// GitHub, which is not held to that rate. When GitHub fails, the forge is taken again at its own pace. The window
    /// is shortened here (50 ms); a fast forge is kept with it.
    #[test]
    fn a_slow_forge_gives_way_to_github_then_is_waited_for() {
        let short = Stall { window: Duration::from_millis(50), min_bytes: 1000 };
        let slow = || {
            let mut fake = Table::new().publishes(Host::Forge, "9.0.0", ZIP).publishes(Host::GitHub, "9.0.0", ZIP);
            fake.slow.push(zip_at(Host::Forge));
            fake
        };
        let mut fake = slow();
        fake.slow.push(zip_at(Host::GitHub));
        let (bytes, lines) = update_through_with(&fake, short);
        assert_eq!(bytes.unwrap(), ZIP);
        assert!(lines[0].contains("git.forge.example sent") && lines[0].contains("given up"), "{lines:?}");
        assert_eq!(lines[1], "mandy-win64.zip of v9.0.0 from GitHub, SHA-256 checked");

        // GitHub serves another zip, or does not answer.
        for down in [false, true] {
            let mut fake = slow().with(&zip_at(Host::GitHub), EVIL);
            if down {
                fake.down.push(zip_at(Host::GitHub));
            }
            let (bytes, lines) = update_through_with(&fake, short);
            assert_eq!(bytes.unwrap(), ZIP);
            assert_eq!((fake.times(&zip_at(Host::Forge)), fake.times(&zip_at(Host::GitHub))), (2, 1));
            assert_eq!(lines.last().unwrap(), "mandy-win64.zip of v9.0.0 from git.forge.example, SHA-256 checked");
        }

        let mut fake = slow();
        fake.slow.clear();
        assert_eq!(update_through_with(&fake, short).0.unwrap(), ZIP);
        assert_eq!(fake.times(&zip_at(Host::GitHub)), 0);
    }

    /// The real client's guarded open ([`pump`]): an answer that does not come, or a body that stops sending, fails
    /// after the window instead of the client's five minutes; a body that comes is read whole.
    #[test]
    fn a_host_that_hangs_is_given_up_after_the_window() {
        let wait = Duration::from_millis(100);
        let started = Instant::now();
        let error = pump(|| { std::thread::sleep(Duration::from_secs(2)); bail!("late") }, "github.com".to_owned(), wait)
            .err()
            .unwrap();
        assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
        assert!(is_unreachable(&error), "{error:#}");

        struct Hangs(bool);
        impl Read for Hangs {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if std::mem::replace(&mut self.0, true) {
                    std::thread::sleep(Duration::from_secs(2));
                    return Ok(0);
                }
                buf[..3].copy_from_slice(b"abc");
                Ok(3)
            }
        }
        let (mut reader, _) = pump(|| Ok((Box::new(Hangs(false)) as Box<dyn Read + Send>, None)), "github.com".to_owned(), wait).unwrap();
        let mut bytes = Vec::new();
        let started = Instant::now();
        let error = reader.read_to_end(&mut bytes).unwrap_err();
        assert_eq!((bytes.as_slice(), error.kind()), (b"abc".as_slice(), std::io::ErrorKind::TimedOut));
        assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());

        let body = vec![7u8; 300 * 1024];
        let sent = body.clone();
        let (mut reader, length) =
            pump(move || Ok((Box::new(std::io::Cursor::new(sent)) as Box<dyn Read + Send>, Some(300 * 1024))), "h".to_owned(), wait)
                .unwrap();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!((bytes, length), (body, Some(300 * 1024)));
    }

    /// As a player met it: an antivirus took `make-pack.exe`, and there was no update at all.
    #[test]
    fn a_native_program_that_cannot_be_written_does_not_keep_the_update_away() {
        let dir = tempfile::tempdir().unwrap();
        let at = |file: &str| dir.path().join(file);
        let files = || [("leonida.exe", "new"), ("native/leonida-native.exe", "new"), ("native/make-pack.exe", "new")].map(|(f, b)| (PathBuf::from(f), b.as_bytes().to_vec())).to_vec();
        fs::create_dir_all(at("native")).unwrap();
        fs::write(at("leonida.exe"), "old").unwrap();
        fs::write(at("native/leonida-native.exe"), "old").unwrap();
        // (A folder where the file is to be written first: refused, as by an antivirus.)
        let refused = replace::staged(&at("native/make-pack.exe"));
        fs::create_dir(&refused).unwrap();
        place(dir.path(), files()).unwrap();
        assert_eq!(fs::read(at("leonida.exe")).unwrap(), b"new");
        assert!(!at("native/leonida-native.exe").exists(), "the one of before does not fit the new leonida.exe");
        assert!(fs::read_to_string(at(LEFT_OUT)).unwrap().contains("make-pack.exe"));
        // The next one has them all, and nothing is said any more.
        fs::remove_dir(&refused).unwrap();
        place(dir.path(), files()).unwrap();
        assert_eq!(fs::read(at("native/make-pack.exe")).unwrap(), b"new");
        assert!(!at(LEFT_OUT).exists());
        // Another file that is refused stops it all, as before.
        fs::create_dir(replace::staged(&at("leonida.exe"))).unwrap();
        let newer = files().into_iter().map(|(file, _)| (file, b"newer".to_vec())).collect();
        assert!(place(dir.path(), newer).is_err());
        assert_eq!((fs::read(at("leonida.exe")).unwrap(), fs::read(at("native/make-pack.exe")).unwrap()), (b"new".to_vec(), b"new".to_vec()));
        fs::remove_dir(replace::staged(&at("leonida.exe"))).unwrap();
        // The game's own file of the same name as one of the native engine's is the game's.
        fs::create_dir_all(at("D3D12")).unwrap();
        fs::create_dir(replace::staged(&at("D3D12/D3D12Core.dll"))).unwrap();
        let two = ["D3D12/D3D12Core.dll", "native/D3D12/D3D12Core.dll"].map(|file| (PathBuf::from(file), b"newer".to_vec())).to_vec();
        assert!(place(dir.path(), two).is_err());
        assert!(at("native/make-pack.exe").exists());
        // One of the native engine's that another program holds: nothing is taken away, and the player is told.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let held = fs::OpenOptions::new().read(true).share_mode(0).open(at("native/make-pack.exe")).unwrap();
            let newer = files().into_iter().map(|(file, _)| (file, b"newer".to_vec())).collect();
            assert!(place(dir.path(), newer).unwrap_err().to_string().starts_with("[in-use]"));
            drop(held);
            assert_eq!(fs::read(at("leonida.exe")).unwrap(), b"new");
            assert!(at("native/leonida-native.exe").exists() && !at(LEFT_OUT).exists());
        }
        assert!(is_native(Path::new("scripts/native/make-pack.exe")) && !is_native(Path::new("leonida.exe")));
    }

    #[test]
        fn archive_extraction_updates_release_files_and_preserves_user_data() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        fs::create_dir_all(&data_dir).unwrap();
        let save_file = data_dir.join("settings.ini");
        fs::write(&save_file, b"heat_haze=off\n").unwrap();

        let zip_path = dir.path().join("release.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zw.start_file("mandy.exe", opts).unwrap();
            zw.write_all(b"NEW-Mandy-CORE").unwrap();
            zw.start_file("mandy-launcher.exe", opts).unwrap();
            zw.write_all(b"NEW-LAUNCHER").unwrap();
            zw.start_file("shader-replace/0123456789abcdef.pixel.dxil", opts)
                .unwrap();
            zw.write_all(b"SHADER").unwrap();
            // Disallowed entries (traversal and user data) must be ignored.
            zw.start_file("../escape.txt", opts).unwrap();
            zw.write_all(b"NOPE").unwrap();
            zw.start_file("data/settings.ini", opts).unwrap();
            zw.write_all(b"OVERWRITE").unwrap();
            zw.finish().unwrap();
        }

        let (launcher, installed_mandy) =
            apply_archive(File::open(&zip_path).unwrap(), dir.path()).unwrap();
        assert!(installed_mandy);
        assert_eq!(launcher.as_deref(), Some(b"NEW-LAUNCHER".as_slice()));
        assert_eq!(fs::read(dir.path().join("mandy.exe")).unwrap(), b"NEW-Mandy-CORE");
        assert_eq!(
            fs::read(dir.path().join("shader-replace/0123456789abcdef.pixel.dxil")).unwrap(),
            b"SHADER"
        );
        // User data untouched!
        assert_eq!(fs::read(&save_file).unwrap(), b"heat_haze=off\n");
        assert!(!dir.path().parent().unwrap().join("escape.txt").exists());
    }

    #[test]
    fn allowed_hosts_are_the_two_release_hosts_only() {
        // GitHub's API, its release downloads and the two hosts they redirect to.
        for url in [
            "https://api.github.com/repos/sample-team/mandy/releases/latest",
            "https://github.com/sample-team/mandy/releases/download/v2.0.5/mandy-win64.zip",
            "https://objects.githubusercontent.com/github-production-release-asset/1/2?X-Amz-Signature=x",
            "https://release-assets.githubusercontent.com/github-production-release-asset/1/2?sp=r&sig=x",
        ] {
            assert_eq!(Host::of(url), Some(Host::GitHub), "{url}");
        }
        // No other host, no look-alike, nothing else of GitHub, no http, no port number, no user part.
        for url in [
            "https://evil.example.com/mandy-win64.zip",
            "https://forge.example/Mandy/Mandy/releases/download/v9.0.0/mandy-win64.zip",
            "https://github.com.evil.example/sample-team/mandy/releases/download/v1/mandy-win64.zip",
            "https://evilgithub.com/sample-team/mandy/releases/download/v1/mandy-win64.zip",
            "https://api.github.com.evil.example/repos/x",
            "https://evil.objects.githubusercontent.com/x",
            "https://raw.githubusercontent.com/sample-team/mandy/main/mandy-win64.zip",
            "https://codeload.github.com/sample-team/mandy/zip/refs/heads/main",
            "https://gist.github.com/x",
            "https://sample-team.github.io/mandy-win64.zip",
            "http://github.com/sample-team/mandy/releases/latest",
            "https://github.com:8443/sample-team/mandy/releases/latest",
            "https://github.com@evil.example/x.zip",
            "https://evil.example?github.com/x",
            "https://evil.example#github.com/x",
            "https://GITHUB.COM.evil.example/x",
        ] {
            assert_eq!(Host::of(url), None, "{url}");
        }
    }

    /// Of the forge, the latest release's description and a release's zip and checksums, and nothing else.
    #[test]
    fn the_forge_gives_a_releases_files_and_nothing_else() {
        for url in [
            "https://git.forge.example/api/v1/repos/Mandy/Mandy/releases/latest",
            "https://git.forge.example/Mandy/Mandy/releases/download/v9.0.0/mandy-win64.zip",
            "https://git.forge.example/Mandy/Mandy/releases/download/v9.0.0/SHA256SUMS.txt",
        ] {
            assert_eq!(Host::of(url), Some(Host::Forge), "{url}");
        }
        for url in [
            "https://git.forge.example/",
            "https://git.forge.example/Mandy/Mandy",
            "https://git.forge.example/Mandy/Mandy/releases",
            "https://git.forge.example/Mandy/Mandy/releases/latest",
            "https://git.forge.example/Mandy/Mandy/raw/branch/main/mandy-win64.zip",
            "https://git.forge.example/Mandy/Mandy/archive/v9.0.0.zip",
            "https://git.forge.example/attachments/0b5a598c-ceb8-453a-b96b-795148bcf850",
            "https://git.forge.example/api/v1/repos/Mandy/Mandy",
            "https://git.forge.example/api/v1/repos/Mandy/Mandy/releases/latest?x=1",
            "https://git.forge.example/api/v1/repos/Mandy/Mandy/releases/latest/",
            "https://git.forge.example/api/v1/repos/someone/Mandy/releases/latest",
            // Another repository, of another owner or of the same one.
            "https://git.forge.example/someone/Mandy/releases/download/v9.0.0/mandy-win64.zip",
            "https://git.forge.example/Mandy/other/releases/download/v9.0.0/mandy-win64.zip",
            "https://git.forge.example/Mandy/Mandy-fork/releases/download/v9.0.0/mandy-win64.zip",
            "https://git.forge.example/mandy/mandy/releases/download/v9.0.0/mandy-win64.zip",
            // Another file, or a way out of the release.
            "https://git.forge.example/Mandy/Mandy/releases/download/v9.0.0/Mandy.exe",
            "https://git.forge.example/Mandy/Mandy/releases/download/v9.0.0/x/mandy-win64.zip",
            "https://git.forge.example/Mandy/Mandy/releases/download/v9.0.0/mandy-win64.zip?x=1",
            "https://git.forge.example/Mandy/Mandy/releases/download/v9.0.0/mandy-win64.zip#x",
            "https://git.forge.example/Mandy/Mandy/releases/download/../mandy-win64.zip",
            "https://git.forge.example/Mandy/Mandy/releases/download/%2e%2e/mandy-win64.zip",
            "https://git.forge.example/Mandy/Mandy/releases/download/x%2f..%2fy/mandy-win64.zip",
            "https://git.forge.example/Mandy/Mandy/releases/download/v1\\..\\x/mandy-win64.zip",
            "https://git.forge.example/Mandy/Mandy/releases/download/x?y/mandy-win64.zip",
            "https://git.forge.example/Mandy/Mandy/releases/download/x#y/mandy-win64.zip",
            "https://git.forge.example/Mandy/Mandy/releases/download//mandy-win64.zip",
            // Another host, http, a port number, a user part.
            "http://git.forge.example/Mandy/Mandy/releases/download/v9.0.0/mandy-win64.zip",
            "https://git.forge.example:8443/Mandy/Mandy/releases/download/v9.0.0/mandy-win64.zip",
            "https://git.forge.example@evil.example/Mandy/Mandy/releases/download/v9.0.0/mandy-win64.zip",
            "https://x@git.forge.example/Mandy/Mandy/releases/download/v9.0.0/mandy-win64.zip",
            "https://git.forge.example.evil.example/Mandy/Mandy/releases/download/v9.0.0/mandy-win64.zip",
            "https://git.forge.examplex/Mandy/Mandy/releases/download/v9.0.0/mandy-win64.zip",
        ] {
            assert_eq!(Host::of(url), None, "{url}");
        }
    }

    /// On GitHub, only Mandy's repository: another repository's releases, Mandy's other pages and any way out of the
    /// release folders are refused. The two download hosts are taken whole (signed paths).
    #[test]
    fn github_addresses_are_mandys_repository_only() {
        for url in [
            "https://github.com/sample-team/mandy/releases/latest",
            "https://github.com/sample-team/mandy/releases/download/v2.0.5-rc.1/SHA256SUMS.txt",
            "https://api.github.com/repos/sample-team/mandy/releases/tags/v2.0.5",
            "https://api.github.com/repos/sample-team/mandy/releases/latest?per_page=1",
            GITHUB_LATEST_SUMS,
        ] {
            assert_eq!(Host::of(url), Some(Host::GitHub), "{url}");
        }
        for url in [
            // Another repository, of another owner or of the same one.
            "https://github.com/someone/mandy/releases/download/v2.0.5/mandy-win64.zip",
            "https://github.com/sample-team/other/releases/download/v2.0.5/mandy-win64.zip",
            "https://github.com/sample-team/mandy-fork/releases/download/v2.0.5/mandy-win64.zip",
            "https://github.com/sample-team/mandyx/releases/latest",
            "https://api.github.com/repos/someone/mandy/releases/latest",
            "https://api.github.com/repos/sample-team/mandy-fork/releases/latest",
            // Mandy's repository, but not its releases.
            "https://github.com/sample-team/mandy",
            "https://github.com/sample-team/mandy/archive/refs/heads/main.zip",
            "https://github.com/sample-team/mandy/releases/tag/v2.0.5",
            "https://github.com/sample-team/mandy/releases/latestx",
            "https://api.github.com/repos/sample-team/mandy",
            "https://api.github.com/repos/sample-team/mandy/contents/x",
            "https://api.github.com/user",
            "https://github.com/?/sample-team/mandy/releases/download/x",
            // A way out of the release folders.
            "https://github.com/sample-team/mandy/releases/download/../../../someone/mandy/releases/download/v1/x.zip",
            "https://github.com/sample-team/mandy/releases/download/%2e%2e/%2E%2E/x.zip",
            "https://github.com/sample-team/mandy/releases/download/v1%2f..%2fx.zip",
            "https://github.com/sample-team/mandy/releases/download/v1\\..\\x.zip",
            "https://api.github.com/repos/sample-team/mandy/releases/../../someone/mandy/releases/latest",
        ] {
            assert_eq!(Host::of(url), None, "{url}");
        }
        for url in [
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/123/456?X-Amz-Signature=x",
            "https://release-assets.githubusercontent.com/github-production-release-asset/123/456?sp=r&sig=x",
        ] {
            assert_eq!(Host::of(url), Some(Host::GitHub), "{url}");
        }
    }

    /// reqwest counts the start address among the earlier ones: the n-th redirect comes with n. Five are followed, not a
    /// sixth.
    #[test]
    fn five_redirects_are_followed_and_not_six() {
        let (from, to) = (zip_at(Host::GitHub), "https://release-assets.githubusercontent.com/x");
        for previous in 1..=MAX_REDIRECTS {
            assert_eq!(may_redirect(&from, previous, to), Ok(()), "redirect {previous}");
        }
        assert!(may_redirect(&from, MAX_REDIRECTS + 1, to).unwrap_err().contains("too many redirects"));
        assert_eq!(MAX_REDIRECTS, 5);
    }

    /// GitHub's redirects go only where GitHub's files are; the forge has none, and none of its own is followed. An
    /// address of neither host leads nowhere.
    #[test]
    fn a_redirect_never_leaves_its_host() {
        let sums = |host: Host| host.file("9.0.0", CHECKSUMS_NAME);
        let (forge, github) = (zip_at(Host::Forge), zip_at(Host::GitHub));
        for (from, to) in [
            (GITHUB_LATEST_SUMS, sums(Host::GitHub).as_str()),
            (sums(Host::GitHub).as_str(), "https://release-assets.githubusercontent.com/x"),
            (github.as_str(), "https://objects.githubusercontent.com/x"),
        ] {
            assert_eq!(may_redirect(from, 1, to), Ok(()), "{from} -> {to}");
        }
        for (from, to) in [
            (github.as_str(), "https://github.com/someone/mandy/releases/download/v1/x.zip"),
            (github.as_str(), "https://evil.example/mandy-win64.zip"),
            (github.as_str(), forge.as_str()),
            (&api(Host::GitHub), &api(Host::Forge)),
            (sums(Host::GitHub).as_str(), sums(Host::Forge).as_str()),
            (forge.as_str(), github.as_str()),
            (forge.as_str(), "https://release-assets.githubusercontent.com/x"),
            (forge.as_str(), "https://objects.githubusercontent.com/x"),
            (forge.as_str(), "https://evil.example/mandy-win64.zip"),
            (forge.as_str(), forge.as_str()),
            (&api(Host::Forge), &api(Host::GitHub)),
            (sums(Host::Forge).as_str(), sums(Host::GitHub).as_str()),
            ("https://evil.example/x", github.as_str()),
            ("", github.as_str()),
        ] {
            assert_eq!(may_redirect(from, 1, to), Err(format!("Refusing a redirect to {to}")), "{from}");
        }
    }

    /// The real client: a redirect [`may_redirect`] refuses is not followed, and the start address is
    /// checked too. A local server stands for the release host (no Internet): it answers only with a redirect.
    #[test]
    fn the_client_follows_no_redirect_to_an_unknown_host() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(
                    b"HTTP/1.1 302 Found\r\nLocation: https://github.com.evil.example/x.zip\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
        });
        let client = Client::builder().redirect(redirect_policy()).build().unwrap();
        let error = client.get(format!("http://127.0.0.1:{port}/start")).send().unwrap_err();
        assert!(error.is_redirect(), "{error:?}");
        let text = format!("{:#}", anyhow::Error::from(error));
        assert!(text.contains("Refusing a redirect to https://github.com.evil.example/x.zip"), "{text}");
        server.join().unwrap();
        // HttpFetch checks the address it starts from as well, before any connection.
        let fetch = HttpFetch::new(http_client(Duration::from_secs(5)).unwrap(), &Known::default());
        let error = fetch.open(&format!("http://127.0.0.1:{port}/start")).err().unwrap();
        assert!(error.to_string().contains("unknown host"), "{error}");
        assert!(!is_unreachable(&error), "a refused address is not a host that cannot be reached");
    }

    /// The names launcher/scripts/make-release.ps1 puts in mandy-win64.zip (its release-entries block) are names this
    /// updater extracts, at the root and in their case; the launcher goes as mandy-launcher.exe (the self-replace),
    /// never as mandy.exe (a plain file beside leonida.exe, which the updater then deletes).
    #[test]
    fn the_release_script_puts_only_names_the_updater_takes() {
        let script = include_str!("../../scripts/make-release.ps1");
        let begin = script.find("# release-entries-begin").expect("release-entries-begin");
        let end = script.find("# release-entries-end").expect("release-entries-end");
        let block = &script[begin..end];
        let mut names: Vec<&str> = Vec::new();
        for piece in block.split('\'').skip(1).step_by(2) {
            if piece.contains('.') && !piece.contains(' ') {
                names.push(piece);
            }
        }
        assert_eq!(
            names,
            [
                "mandy-launcher.exe",
                "leonida.exe",
                "pipeline-recipes.bin",
                "vcruntime140.dll",
                "vcruntime140_1.dll",
                "msvcp140.dll"
            ]
        );
        for name in &names {
            assert_eq!(allowed_release_entry(name), Some(PathBuf::from(name)), "{name}");
        }
        assert!(!names.contains(&"mandy.exe"));
        // The native engine's programs, each by its name.
        let of_native = &script[script.find("# native-entries-begin").unwrap()..script.find("# native-entries-end").unwrap()];
        for file in crate::native_engine::FILES {
            assert!(of_native.contains(&format!("'{file}'")), "{file}");
            assert_eq!(allowed_release_entry(file), Some(PathBuf::from(file)), "{file}");
            let shipped = format!("{}/{file}", crate::native_engine::SHIPPED_IN);
            assert_eq!(allowed_release_entry(&shipped), Some(PathBuf::from(&shipped)), "{shipped}");
        }
        assert!(of_native.contains("$entries[\"scripts/$file\"]"), "where every launcher takes them");
        let linux = include_str!("../../scripts/make-release-linux.sh");
        let of_linux = linux.lines().find(|line| line.contains("\"scripts/native/$file\"")).expect("there on Linux, too");
        for file in crate::native_engine::FILES {
            assert!(of_linux.contains(&format!(" {}", file.trim_start_matches("native/"))), "{file}");
        }
        assert_eq!(of_native.matches("'native/").count(), crate::native_engine::FILES.len());
        for other in ["native/another.dll", "native/D3D12/d3d12SDKLayers.dll", "native/program/render.pack", "native/x/leonida-native.exe", "native"] {
            assert_eq!(allowed_release_entry(other), None, "{other}");
        }
        // The compiled replacement shaders, in one file under shader-replace/ where the game reads them beside leonida.exe; and the small ones of the
        // releases up to 2.2.7, for who goes back to one.
        const PACKED: &str = "shader-replace/packed/all.bin";
        assert!(script.contains(&format!("$entries['{PACKED}']")), "the release holds shader-replace");
        assert!(linux.contains(&format!("put \"${{in[shader-pack]}}\" {PACKED}")) && !linux.contains("\"$files/shader-replace\""), "on Linux, too");
        for name in [PACKED, "shader-replace/heap-2097152/0123456789abcdef.compute.dxil"] {
            assert_eq!(allowed_release_entry(name), Some(PathBuf::from(name)), "{name}");
        }
        assert!(script.contains("\"$hash  $AssetName`n\""), "SHA256SUMS.txt line");
        assert!(script.contains(&format!("$entries['{}']", linux_launcher::SUM_ENTRY)) && script.contains(LINUX_NAME));
        assert!(script.contains(&format!("$entries['{}']", mac_app::SUM_ENTRY)) && script.contains(MAC_NAME));
        assert_eq!(allowed_release_entry(mac_app::SUM_ENTRY), None, "every other launcher passes over it");
        let line = format!("{}  {ASSET_NAME}\n", "ab".repeat(32));
        assert_eq!(parse_checksum(&line, ASSET_NAME), Some("ab".repeat(32)));
    }

    /// It is beside the zip of a release, with the sum this launcher has, and from no address that is not a zip's.
    #[test]
    fn the_driver_for_a_bc_250_is_taken_beside_a_release_and_only_with_its_sum() {
        let known = address_book::tests::known("9.0.0", "", &["https://one.example/files/mandy-win64.zip", "https://two.example/other"], true);
        let offer = known_offer(&known, BC250_NAME, &sha256(b"driver"), 6);
        assert_eq!((offer.file, offer.size, offer.version.as_str()), (BC250_NAME, Some(6), CURRENT_VERSION));
        let one = format!("https://one.example/files/{BC250_NAME}");
        assert_eq!(offer.addresses(), [one.clone()]);
        let dir = tempfile::tempdir().unwrap();
        let take = |file: &[u8]| {
            let only = Offer { sources: vec![Source::Address(one.clone())], ..offer.clone() };
            let mut fake = Table::new().with(&one, file);
            fake.known = only.addresses();
            download_verified_zip_with(&fake, &only, Some(dir.path()), &|_, _, _, _| {})
        };
        assert_eq!(fs::read(take(b"driver").unwrap().path()).unwrap(), b"driver");
        let error = format!("{:#}", take(b"other!").unwrap_err());
        assert!(error.contains("SHA-256 mismatch") && error.contains(BC250_NAME), "{error}");
        if let Some(repository) = Host::Forge.repository() {
            assert_eq!(Host::of(&format!("{repository}/releases/download/v9.0.0/{BC250_NAME}")), Some(Host::Forge));
        }
    }

    /// A zip make-release.ps1 made: `MANDY_RELEASE_DIR=<its -Out folder> cargo test -- --ignored release_zip`.
    /// Every entry is one the updater extracts, the launcher is mandy-launcher.exe, no mandy.exe, SHA256SUMS.txt
    /// holds the zip's SHA-256, and the updater's own extraction takes it into an empty folder.
    #[test]
    #[ignore]
    fn release_zip_is_accepted_by_the_updater() {
        let dir = PathBuf::from(std::env::var_os("MANDY_RELEASE_DIR").expect("MANDY_RELEASE_DIR"));
        let zip_path = dir.join(ASSET_NAME);
        let bytes = fs::read(&zip_path).unwrap();
        assert!(bytes.len() as u64 <= MAX_RELEASE_ZIP);
        let sums = fs::read_to_string(dir.join(CHECKSUMS_NAME)).unwrap();
        let expected = parse_checksum(&sums, ASSET_NAME).expect("a line for mandy-win64.zip");
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), expected);

        let mut archive = ZipArchive::new(File::open(&zip_path).unwrap()).unwrap();
        let mut names = Vec::new();
        for i in 0..archive.len() {
            let member = archive.by_index(i).unwrap();
            let name = member.name().to_owned();
            assert!(!member.is_dir(), "{name}");
            assert!(member.size() <= MAX_RELEASE_MEMBER, "{name}");
            if name == linux_launcher::SUM_ENTRY || name == mac_app::SUM_ENTRY {
                continue;
            }
            assert_eq!(allowed_release_entry(&name), Some(PathBuf::from(&name)), "{name}");
            names.push(name);
        }
        // Beside it: the Mac's installer and the Linux launcher it speaks of.
        let mac = mac_app::sum_in(File::open(&zip_path).unwrap()).unwrap();
        assert_eq!(mac, parse_checksum(&sums, MAC_NAME));
        if let Some(mac) = mac {
            assert_eq!(sha256(&fs::read(dir.join(MAC_NAME)).unwrap()), mac);
        }
        let linux = linux_launcher::sum_in(File::open(&zip_path).unwrap()).unwrap();
        assert_eq!(linux, parse_checksum(&sums, LINUX_NAME));
        if let Some(linux) = linux {
            assert_eq!(sha256(&fs::read(dir.join(LINUX_NAME)).unwrap()), linux);
        }
        for required in ["mandy-launcher.exe", "leonida.exe", "pipeline-recipes.bin"] {
            assert!(names.iter().any(|n| n == required), "{required} missing: {names:?}");
        }
        assert!(!names.iter().any(|n| n.eq_ignore_ascii_case("mandy.exe")), "{names:?}");
        let replacements: Vec<_> = names.iter().filter(|n| n.starts_with("shader-replace/")).collect();
        assert_eq!(replacements, ["shader-replace/packed/all.bin"]);

        let install = tempfile::tempdir().unwrap();
        let (launcher, installed_mandy_exe) = apply_archive(File::open(&zip_path).unwrap(), install.path()).unwrap();
        assert!(launcher.is_some(), "the launcher is replaced");
        assert!(!installed_mandy_exe, "mandy.exe would make the updater delete leonida.exe");
        assert!(install.path().join("leonida.exe").is_file());
        assert!(install.path().join("pipeline-recipes.bin").is_file());
        println!("accepted: {names:?}, sha256 {expected}");
    }

    /// Network: `cargo test -- --ignored release_is_usable --nocapture`. The host's latest release, its checksums and its
    /// zip, through the launcher's own client.
    fn latest_release_is_usable(host: Host) {
        let fetch = HttpFetch::new(http_client(Duration::from_secs(300)).unwrap(), &Known::default());
        let latest = Latest::ask(&fetch, host, &Known::default());
        assert_eq!(latest.silence(), None);
        let Latest::Release(release) = &latest else { panic!("its latest release is not a version") };
        let sha256 = match Word::ask(&fetch, host, &latest, &release.version) {
            Word::Has(sha256) => sha256,
            other => panic!("{other}"),
        };
        assert!(release.digest.as_ref().is_none_or(|digest| *digest == sha256), "its API and its SHA256SUMS.txt agree");
        let offer = Offer { file: ASSET_NAME, version: release.version.clone(), sha256, sources: [host, other(host)].map(Source::Host).to_vec(), size: release.size, both: false };
        download_zip_from(&fetch, &offer, &Source::Host(host), None, &|_, _, _, _| {}, Some(FIRST_HOST_STALL)).unwrap();
        println!("{}: v{} {} ({:?} bytes)", host.name(), offer.version, offer.sha256, offer.size);
    }

    #[test]
    #[ignore = "network"]
    fn forge_release_is_usable() {
        latest_release_is_usable(Host::Forge);
    }

    #[test]
    #[ignore = "network"]
    fn github_release_is_usable() {
        latest_release_is_usable(Host::GitHub);
    }

    /// Network: `cargo test -- --ignored both_hosts_agree --nocapture`. What a launcher older than every release is
    /// offered now.
    #[test]
    #[ignore = "network"]
    fn both_hosts_agree_on_the_latest_release() {
        let fetch = HttpFetch::new(http_client(Duration::from_secs(300)).unwrap(), &Known::default());
        let sides = Sides::ask(&fetch, &Known::default());
        let offer = find(&fetch, &sides, &sides.newer_than("0.0.0"), &|line| println!("{line}")).unwrap().unwrap();
        assert_eq!(offer.sources, Host::BOTH.map(Source::Host));
        println!("offered: v{} {}", offer.version, offer.sha256);
    }
}
