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
use crate::config::Config;

/// Mandy's repository on GitHub, `owner/name`: the one source for versions and checksums. The number of a release, its
/// notes, its page and its SHA256SUMS.txt come from there and nowhere else, for the updates and for the standalone
/// install alike. When GitHub cannot be reached there is no update: no other host is asked.
pub(crate) const GITHUB_REPO: &str = "MandyFR/mandy";

/// Where the mirror serves the files of a release (`<this>v<version>/mandy-win64.zip`). It is only ever a second place to
/// download the zip from, kept when its SHA-256 is the one GitHub's SHA256SUMS.txt gives: nothing it says about a
/// release is read.
const MIRROR_DOWNLOADS: &str = "https://clearfieldswimming.com/leonida/mandy/releases/download/";

/// GitHub's description of the latest release: what the updater offers, and what a standalone launcher installs when its
/// own release is gone.
pub(crate) fn latest_api() -> String {
    format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest")
}

/// GitHub's description of the release of one tag (`v2.0.0`), whatever the latest is: a standalone launcher installs its
/// own version (the latest only when that release is gone, see `selfinstall::resolve_release`).
pub(crate) fn tag_api(version: &str) -> String {
    format!("https://api.github.com/repos/{GITHUB_REPO}/releases/tags/v{version}")
}

fn latest_page() -> String {
    format!("https://github.com/{GITHUB_REPO}/releases/latest")
}

/// A host the release's zip is downloaded from: GitHub first, the mirror when GitHub does not give it
/// ([`download_verified_zip_with`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ZipHost {
    GitHub,
    Mirror,
}

impl ZipHost {
    fn name(self) -> &'static str {
        match self {
            ZipHost::GitHub => "GitHub",
            ZipHost::Mirror => "the mirror",
        }
    }

    /// The zip's address there: the one GitHub's metadata name, or the same tag's file on the mirror (its address is
    /// made here, the mirror is not asked where it is).
    fn zip_url(self, info: &UpdateInfo) -> Result<String> {
        let (url, allowed) = match self {
            ZipHost::GitHub => {
                let url = info.asset_url.clone().context("Release is missing mandy-win64.zip")?;
                let allowed = allowed_update_url(&url);
                (url, allowed)
            }
            ZipHost::Mirror => {
                let url = format!("{MIRROR_DOWNLOADS}v{}/{ASSET_NAME}", info.latest_version);
                let allowed = allowed_mirror_zip(&url);
                (url, allowed)
            }
        };
        ensure!(allowed, "Refusing download from an unknown host");
        Ok(url)
    }
}

/// How slow GitHub's download of the zip may be before it is given up for the mirror's: fewer than `min_bytes` in
/// `window` (no answer at all included). The mirror keeps the client's own timeouts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stall {
    pub window: Duration,
    pub min_bytes: u64,
}

/// GitHub is given up under about 100 KB/s held for 20 s.
pub(crate) const GITHUB_STALL: Stall = Stall { window: Duration::from_secs(20), min_bytes: 20 * 100 * 1024 };

/// The connection to GitHub for the zip: given up after this (the mirror keeps the client's 15 s).
const GITHUB_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub const ASSET_NAME: &str = "mandy-win64.zip";
pub const CHECKSUMS_NAME: &str = "SHA256SUMS.txt";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const MAX_RELEASE_ZIP: u64 = 256 * 1024 * 1024;
const MAX_RELEASE_MEMBER: u64 = 128 * 1024 * 1024;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_name: String,
    pub release_url: String,
    pub notes: String,
    pub asset_url: Option<String>,
    pub asset_size: Option<u64>,
    pub checksums_url: Option<String>,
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

/// An answer of HTTP 404: the release (or file) is not there. Told apart from a connection that fails.
#[derive(Debug)]
pub(crate) struct NotFound(pub(crate) String);

impl std::fmt::Display for NotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} returned HTTP 404 Not Found", self.0)
    }
}

impl std::error::Error for NotFound {}

/// The error, or one it was made from, is an HTTP 404.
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

/// Why GitHub gave neither a version nor checksums, when it is not the release's fault. The code in brackets starts the
/// error's text: the front end shows its own sentence for it, in the player's language (`releaseError.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoMetadata {
    Unreachable,
    RateLimited,
}

impl std::fmt::Display for NoMetadata {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NoMetadata::Unreachable => "[github-unreachable] GitHub cannot be reached. Check your connection and try again later",
            NoMetadata::RateLimited => "[github-rate-limited] GitHub takes no more requests from this connection for now. Try again later",
        })
    }
}

/// `error`, said as a [`NoMetadata`] when GitHub could not be reached or refuses requests for now.
fn metadata_error(error: anyhow::Error) -> anyhow::Error {
    if is_rate_limited(&error) {
        error.context(NoMetadata::RateLimited)
    } else if is_unreachable(&error) {
        error.context(NoMetadata::Unreachable)
    } else {
        error
    }
}

/// GitHub's API gives `null` for a release without a title or notes.
fn null_as_empty<'de, D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

/// A release as GitHub's API describes it.
#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default, deserialize_with = "null_as_empty")]
    name: String,
    #[serde(default, deserialize_with = "null_as_empty")]
    body: String,
    #[serde(default, deserialize_with = "null_as_empty")]
    html_url: String,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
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

pub fn is_newer(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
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
        if hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && (name.eq_ignore_ascii_case(filename)
                || Path::new(name)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(filename)))
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// The only addresses a release's metadata and checksums are read from, and GitHub's download of the zip: over https, the
/// exact host name (no port number, no user part). Only Mandy's repository ([`GITHUB_REPO`]): its releases in the API,
/// its release downloads and its latest release page. The two hosts GitHub's downloads redirect to are taken whole
/// (their paths are signed and change). The mirror is not one of them: see [`allowed_mirror_zip`].
pub(crate) fn allowed_update_url(url: &str) -> bool {
    let Some((host, path)) = https_parts(url) else { return false };
    match host {
        "api.github.com" => plain_path(path) && path.starts_with(&format!("/repos/{GITHUB_REPO}/releases/")),
        "github.com" => {
            let latest = format!("/{GITHUB_REPO}/releases/latest");
            plain_path(path)
                && (path.starts_with(&format!("/{GITHUB_REPO}/releases/download/"))
                    || path == latest
                    || path.starts_with(&format!("{latest}/")))
        }
        "objects.githubusercontent.com" | "release-assets.githubusercontent.com" => true,
        _ => false,
    }
}

/// The only addresses opened on the mirror: `mandy-win64.zip` of a release ([`MIRROR_DOWNLOADS`]). Not its API, its pages
/// or its SHA256SUMS.txt.
fn allowed_mirror_zip(url: &str) -> bool {
    url.strip_prefix(MIRROR_DOWNLOADS)
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(tag, file)| !tag.is_empty() && plain_path(tag) && !tag.contains(['?', '#']) && file == ASSET_NAME)
}

/// The addresses the zip is downloaded from: GitHub's and the mirror's.
pub(crate) fn allowed_zip_url(url: &str) -> bool {
    allowed_update_url(url) || allowed_mirror_zip(url)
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
/// side it started on: one to GitHub is never sent to the mirror, nor one to the mirror anywhere but its own zips.
fn may_redirect(start: &str, previous: usize, url: &str) -> std::result::Result<(), String> {
    let allowed = if allowed_mirror_zip(start) { allowed_mirror_zip(url) } else { allowed_update_url(url) };
    if previous > MAX_REDIRECTS {
        Err(format!("too many redirects (more than {MAX_REDIRECTS})"))
    } else if allowed {
        Ok(())
    } else {
        Err(format!("Refusing a redirect to an unknown host: {url}"))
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

pub(crate) fn http_client(timeout: Duration) -> Result<Client> {
    http_client_with(Duration::from_secs(15), timeout)
}

fn http_client_with(connect: Duration, timeout: Duration) -> Result<Client> {
    Client::builder()
        .connect_timeout(connect)
        .timeout(timeout)
        .redirect(redirect_policy())
        // GitHub's API refuses a request without one; no token is sent (its public API).
        .user_agent(format!("Mandy-Launcher/{CURRENT_VERSION}"))
        .build()
        .context("Creating HTTP client for updater")
}

/// Remove any `.old` / `.new` launcher artifact left behind by a previous self-update.
pub fn cleanup_old_launcher() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let old = append_suffix(&exe, ".old");
    if old.is_file() {
        let _ = fs::remove_file(&old);
    }
    let staged = append_suffix(&exe, ".new");
    if staged.is_file() {
        let _ = fs::remove_file(&staged);
    }
    // Runtime DLLs an update moved aside because this launcher had them loaded.
    if let Some(dir) = exe.parent() {
        for dll in ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"] {
            let aside = append_suffix(&dir.join(dll), ".old");
            if aside.is_file() {
                let _ = fs::remove_file(&aside);
            }
        }
    }
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

/// How long GitHub is left alone after it refused a request ([`RateLimited`]).
const RATE_LIMIT_HOLD: Duration = Duration::from_secs(15 * 60);

/// What GitHub answered about the latest release, kept so that one launch asks it once: the start's check, a click on
/// the version and the install share the answer. A check that could not reach GitHub is not kept, a refusal is kept for
/// [`RATE_LIMIT_HOLD`].
pub(crate) struct LaunchCheck(Mutex<Option<Answer>>);

enum Answer {
    Release(UpdateInfo),
    Refused(Instant),
}

static LAUNCH_CHECK: LaunchCheck = LaunchCheck::new();

impl LaunchCheck {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// The answer kept, or GitHub's ([`check_with`]). Two checks at the same time make one request.
    pub(crate) fn check(&self, fetch: &dyn Fetch) -> Result<UpdateInfo> {
        let mut kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match &*kept {
            Some(Answer::Release(info)) => return Ok(info.clone()),
            Some(Answer::Refused(at)) if at.elapsed() < RATE_LIMIT_HOLD => {
                return Err(metadata_error(RateLimited("api.github.com".to_owned()).into()));
            }
            _ => {}
        }
        let answer = check_with(fetch);
        *kept = match &answer {
            Ok(info) => Some(Answer::Release(info.clone())),
            Err(error) if is_rate_limited(error) => Some(Answer::Refused(Instant::now())),
            Err(_) => None,
        };
        answer
    }

    /// After an install that failed: the release may have been replaced since, the next check asks GitHub again.
    fn forget_release(&self) {
        let mut kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*kept, Some(Answer::Release(_))) {
            *kept = None;
        }
    }
}

/// The latest release, from GitHub ([`GITHUB_REPO`]) alone, asked once per launch ([`LaunchCheck`]).
pub fn check() -> Result<UpdateInfo> {
    LAUNCH_CHECK.check(&HttpFetch(http_client(Duration::from_secs(20))?))
}

/// The latest release through `fetch`.
fn check_with(fetch: &dyn Fetch) -> Result<UpdateInfo> {
    release_info(fetch, &latest_api())
}

/// What one release (the JSON of GitHub's release API at `url`) offers, read through `fetch`.
pub(crate) fn release_info(fetch: &dyn Fetch, url: &str) -> Result<UpdateInfo> {
    let body = fetch
        .text(url, 4 * 1024 * 1024)
        .context("Checking GitHub for Mandy releases")
        .map_err(metadata_error)?;
    let release: GitHubRelease = serde_json::from_str(&body).context("Parsing the GitHub release metadata")?;
    let latest_version = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_owned();
    let asset = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(ASSET_NAME));
    let checksums = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(CHECKSUMS_NAME));
    let update_available = is_newer(CURRENT_VERSION, &latest_version) && asset.is_some();

    Ok(UpdateInfo {
        current_version: CURRENT_VERSION.to_owned(),
        latest_version,
        update_available,
        release_name: if release.name.trim().is_empty() {
            release.tag_name
        } else {
            release.name
        },
        release_url: if release.html_url.is_empty() {
            latest_page()
        } else {
            release.html_url
        },
        notes: release.body,
        asset_url: asset.map(|a| a.browser_download_url.clone()),
        asset_size: asset.map(|a| a.size),
        checksums_url: checksums.map(|a| a.browser_download_url.clone()),
    })
}

/// Reads a URL: HTTP through reqwest in the launcher, a table of answers in the tests (no network).
pub(crate) trait Fetch {
    /// The body as a stream, and its length when the server says it. An answer that is not a success is an error.
    fn open(&self, url: &str) -> Result<(Box<dyn Read>, Option<u64>)>;

    /// The body as text, at most `limit` bytes: a release's metadata or its checksums, from GitHub only
    /// ([`allowed_update_url`]).
    fn text(&self, url: &str, limit: u64) -> Result<String> {
        ensure!(allowed_update_url(url), "Refusing to read {url}: versions and checksums come from GitHub only");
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

pub(crate) struct HttpFetch(pub(crate) Client);

/// The longest a small answer (a release's metadata, SHA256SUMS.txt) takes, whatever the client's own timeout (five
/// minutes for the zip).
const SMALL_ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

impl HttpFetch {
    fn send(&self, url: &str, timeout: Option<Duration>) -> Result<(Box<dyn Read + Send>, Option<u64>)> {
        ensure!(allowed_zip_url(url), "Refusing to connect to an unknown host: {url}");
        let host = url.trim_start_matches("https://").split('/').next().unwrap_or(url).to_owned();
        let mut request = self.0.get(url).header("Accept", "application/json, application/octet-stream, */*");
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        let response = match request.send() {
            Ok(response) => response,
            // A redirect refused (redirect_policy) is an answer, not a host that cannot be reached.
            Err(error) if error.is_redirect() => return Err(error).with_context(|| format!("Connecting to {url}")),
            Err(error) => return Err(anyhow!(error).context(Unreachable(host)).context(format!("Connecting to {url}"))),
        };
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(NotFound(url.to_owned()).into());
        }
        if matches!(response.status().as_u16(), 403 | 429) {
            return Err(anyhow!("{url} returned HTTP {}", response.status()).context(RateLimited(host)));
        }
        if response.status().is_server_error() {
            return Err(anyhow!("{url} returned HTTP {}", response.status()).context(Unreachable(host)));
        }
        ensure!(response.status().is_success(), "{url} returned HTTP {}", response.status());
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
        ensure!(allowed_zip_url(url), "Refusing to connect to an unknown host: {url}");
        // Its own client: a short connection timeout; the total one bounds how long the thread can stay behind.
        let fetch = HttpFetch(http_client_with(GITHUB_CONNECT_TIMEOUT, Duration::from_secs(300))?);
        let host = url.trim_start_matches("https://").split('/').next().unwrap_or(url).to_owned();
        let owned = url.to_owned();
        pump(move || fetch.send(&owned, None), host, stall.window)
    }

    fn text(&self, url: &str, limit: u64) -> Result<String> {
        ensure!(allowed_update_url(url), "Refusing to read {url}: versions and checksums come from GitHub only");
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
        let _ = writeln!(log, "[updater] {text}");
    }
}

fn download_verified_zip(
    app: &AppHandle,
    client: &Client,
    info: &UpdateInfo,
    dir: &Path,
    base: &Path,
) -> Result<NamedTempFile> {
    download_verified_zip_with(&HttpFetch(client.clone()), info, Some(dir), &|stage, message, bytes, total| {
        if stage == SOURCE_STAGE {
            log_line(base, &message);
        } else {
            emit_progress(app, stage, message, bytes, total)
        }
    })
}

/// A failure on this PC (the temporary file), not of the host: the other host is not tried for it.
#[derive(Debug)]
struct LocalFailure(&'static str);

impl std::fmt::Display for LocalFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for LocalFailure {}

fn local(what: &'static str) -> impl FnOnce(std::io::Error) -> anyhow::Error {
    move |error| anyhow::Error::new(error).context(LocalFailure(what))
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

/// Downloads mandy-win64.zip from `from` into a temporary file, within the size limit, and gives it only when its
/// SHA-256 is `expected`. With `stall`, the download is given up when it is that slow ([`Stall`]).
fn download_zip_from(
    fetch: &dyn Fetch,
    info: &UpdateInfo,
    from: ZipHost,
    expected_hash: &str,
    dir: Option<&Path>,
    progress: Progress<'_>,
    stall: Option<Stall>,
) -> Result<NamedTempFile> {
    let host = from.name();
    let asset_url = from.zip_url(info)?;
    let asset_size = info.asset_size.filter(|&size| size > 0);
    let downloading = format!("Downloading Mandy v{} from {host}…", info.latest_version);
    progress("downloading", downloading.clone(), 0, asset_size);
    let (mut response, length) = match stall {
        Some(stall) => fetch.open_guarded(&asset_url, stall),
        None => fetch.open(&asset_url),
    }
    .context("Downloading mandy-win64.zip")?;
    let total = length.or(asset_size);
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
        "SHA-256 mismatch for {ASSET_NAME} from {host}: expected {expected_hash}, got {actual_hash}"
    );
    Ok(temp)
}

/// Downloads the release's SHA256SUMS.txt from GitHub, then its mandy-win64.zip: from GitHub, and from the mirror's
/// release of the same tag when GitHub does not have the file, cannot be reached (HTTP 5xx), cuts the download, is too
/// slow ([`GITHUB_STALL`]: under about 100 KB/s for 20 s, its connection given 10 s) or serves a zip whose SHA-256 is not
/// the one SHA256SUMS.txt names. When GitHub was only slow and the mirror fails too, GitHub is taken again at its own
/// pace. Wherever the zip comes from, it is given only with the SHA-256 of GitHub's SHA256SUMS.txt, within the size
/// limits, and a temporary file goes otherwise. Without GitHub's SHA256SUMS.txt nothing is downloaded. `dir` is where
/// the temporary file is made (the system's temporary folder when absent or not writable). Where each file came from,
/// and a switch of host, are told as [`SOURCE_STAGE`] progress lines.
pub(crate) fn download_verified_zip_with(
    fetch: &dyn Fetch,
    info: &UpdateInfo,
    dir: Option<&Path>,
    progress: Progress<'_>,
) -> Result<NamedTempFile> {
    download_verified_zip_tuned(fetch, info, dir, progress, GITHUB_STALL)
}

/// [`download_verified_zip_with`], GitHub given up as slow as `github_stall` says.
fn download_verified_zip_tuned(
    fetch: &dyn Fetch,
    info: &UpdateInfo,
    dir: Option<&Path>,
    progress: Progress<'_>,
    github_stall: Stall,
) -> Result<NamedTempFile> {
    let checksums_url = info
        .checksums_url
        .as_deref()
        .context("Release is missing SHA256SUMS.txt — cannot verify update integrity")?;
    ensure!(
        allowed_update_url(checksums_url),
        "Refusing checksums from an unknown host"
    );

    progress(
        "checking",
        format!("Fetching checksums for v{} from GitHub…", info.latest_version),
        0,
        info.asset_size,
    );
    let sums_text = fetch
        .text(checksums_url, 1024 * 1024)
        .context("Downloading SHA256SUMS.txt")
        .map_err(metadata_error)?;
    let expected_hash = parse_checksum(&sums_text, ASSET_NAME)
        .with_context(|| format!("SHA256SUMS.txt did not contain a SHA-256 entry for {ASSET_NAME}"))?;

    progress(
        SOURCE_STAGE,
        format!("{CHECKSUMS_NAME} of v{} from GitHub", info.latest_version),
        0,
        None,
    );

    let mut failures: Vec<(ZipHost, anyhow::Error)> = Vec::new();
    let mut attempts = vec![(ZipHost::GitHub, Some(github_stall)), (ZipHost::Mirror, None)];
    let mut next = 0;
    while let Some(&(host, stall)) = attempts.get(next) {
        next += 1;
        if let Some((failed, error)) = failures.last() {
            progress(
                SOURCE_STAGE,
                format!("{} did not give {ASSET_NAME} ({error:#}): downloading it from {} instead", failed.name(), host.name()),
                0,
                None,
            );
        }
        match download_zip_from(fetch, info, host, &expected_hash, dir, progress, stall) {
            Ok(temp) => {
                progress(
                    SOURCE_STAGE,
                    format!(
                        "{ASSET_NAME} of v{} from {}, SHA-256 checked against the {CHECKSUMS_NAME} of GitHub",
                        info.latest_version,
                        host.name()
                    ),
                    0,
                    None,
                );
                return Ok(temp);
            }
            Err(error) if error.downcast_ref::<LocalFailure>().is_some() => return Err(error),
            Err(error) => {
                if error.downcast_ref::<TooSlow>().is_some() {
                    attempts.push((ZipHost::GitHub, None));
                }
                failures.push((host, error));
            }
        }
    }
    let tried: Vec<String> = failures.iter().map(|(host, error)| format!("from {} ({error:#})", host.name())).collect();
    bail!("{ASSET_NAME} of v{} could not be downloaded {}", info.latest_version, tried.join(", nor "))
}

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
    match (first, second) {
        (
            "mandy.exe" | "leonida.exe" | "mandy-launcher.exe" | "LICENSE" | "README.md"
            // Microsoft's Visual C++ runtime, shipped beside leonida.exe (app-local copy): the game's own imports.
            | "vcruntime140.dll" | "vcruntime140_1.dll" | "msvcp140.dll"
            // The shipped pipeline list (recipes, no shader code), made before the game on a first start.
            | "pipeline-recipes.bin"
            | "CHANGELOG.md",
            None,
        ) => Some(clean),
        ("scripts" | "licenses" | "shader-replace", Some(_)) => Some(clean),
        _ => None,
    }
}

pub(crate) fn write_atomic_file(dest: &Path, bytes: &[u8]) -> Result<()> {
    let parent = dest
        .parent()
        .context("Missing destination parent directory")?;
    fs::create_dir_all(parent)
        .with_context(|| format!("Creating folder {}", parent.display()))?;
    let mut temp = NamedTempFile::new_in(parent)
        .with_context(|| format!("Creating temp file in {}", parent.display()))?;
    temp.write_all(bytes)
        .with_context(|| format!("Writing {}", dest.display()))?;
    temp.flush()?;
    match temp.persist(dest) {
        Ok(_) => Ok(()),
        Err(err) => {
            // On Windows `persist` fails if destination is read-only or locked; try explicit replace.
            let file = err.file;
            if dest.exists() && fs::remove_file(dest).is_err() {
                // A DLL this launcher itself has loaded (vcruntime140.dll and its
                // kin sit beside Mandy.exe and are found there first) cannot be
                // deleted while it runs, but Windows lets it be renamed: move it
                // aside as `.old` (removed at the next start) and write the new one.
                let aside = append_suffix(dest, ".old");
                let _ = fs::remove_file(&aside);
                fs::rename(dest, &aside).with_context(|| {
                    format!(
                        "Could not replace {} — close Mandy / the game before updating",
                        dest.display()
                    )
                })?;
            }
            file.persist(dest)
                .map(|_| ())
                .map_err(|e| anyhow!("Replacing {}: {}", dest.display(), e.error))
        }
    }
}

fn self_replace_executable(current_exe: &Path, new_bytes: &[u8]) -> Result<()> {
    let parent = current_exe
        .parent()
        .context("Current launcher path has no parent directory")?;
    let staged = append_suffix(current_exe, ".new");
    let backup = append_suffix(current_exe, ".old");

    {
        let mut f = File::create(&staged)
            .with_context(|| format!("Staging {}", staged.display()))?;
        f.write_all(new_bytes)
            .with_context(|| format!("Writing {}", staged.display()))?;
        f.flush()?;
    }

    if backup.exists() {
        let _ = fs::remove_file(&backup);
    }

    // Windows allows renaming a running executable on the same volume.
    fs::rename(current_exe, &backup).with_context(|| {
        format!(
            "Backing up running launcher in {} before replacement",
            parent.display()
        )
    })?;

    if let Err(err) = fs::rename(&staged, current_exe) {
        let _ = fs::rename(&backup, current_exe);
        let _ = fs::remove_file(&staged);
        return Err(err).with_context(|| format!("Installing updated {}", current_exe.display()));
    }

    Ok(())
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
        if rel == Path::new("mandy-launcher.exe") {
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

/// Extract validated payload entries from `archive_file` into `install_dir`.
/// Returns any new `mandy-launcher.exe` bytes separately so the caller can perform
/// self-replacement only after every non-launcher file (including `mandy.exe`) succeeds.
pub(crate) fn apply_archive(archive_file: File, install_dir: &Path) -> Result<(Option<Vec<u8>>, bool)> {
    let ReleaseFiles { mut entries, launcher } = read_release_archive(archive_file)?;
    let installed_mandy_exe = entries.iter().any(|(rel, _)| rel == Path::new("mandy.exe"));

    // Replace mandy.exe first so if an external game process holds a lock we abort cleanly
    // before touching the other files or the launcher executable.
    entries.sort_by_key(|(rel, _)| if rel == Path::new("mandy.exe") { 0 } else { 1 });

    for (rel, bytes) in entries {
        let dest = install_dir.join(&rel);
        write_atomic_file(&dest, &bytes)?;
    }

    Ok((launcher, installed_mandy_exe))
}

/// Download, SHA-256 verify, extract, self-replace, and relaunch Mandy from the latest release (see [`check`]).
pub fn install_and_restart(app: &AppHandle, base: &Path, core_exe: &Path) -> Result<UpdateInfo> {
    let installed = install_latest(app, base, core_exe);
    if installed.is_err() {
        LAUNCH_CHECK.forget_release();
    }
    installed
}

/// Linux: an update replaces leonida.exe and its files and leaves the launcher as it is (the releases hold none for
/// Linux), so the launcher's own version no longer says what is installed. This file in the launcher's folder does.
#[cfg(target_os = "linux")]
const RUNTIME_VERSION_FILE: &str = "runtime-version.txt";

/// `info` against the runtime that is installed, when an update made it newer than this launcher.
#[cfg(target_os = "linux")]
pub fn against_installed_runtime(mut info: UpdateInfo, base: &Path) -> UpdateInfo {
    if let Ok(text) = fs::read_to_string(base.join(RUNTIME_VERSION_FILE))
        && is_newer(&info.current_version, text.trim())
    {
        info.current_version = text.trim().to_owned();
        info.update_available &= is_newer(&info.current_version, &info.latest_version);
    }
    info
}

#[cfg(not(target_os = "linux"))]
pub fn against_installed_runtime(info: UpdateInfo, _base: &Path) -> UpdateInfo {
    info
}

fn install_latest(app: &AppHandle, base: &Path, core_exe: &Path) -> Result<UpdateInfo> {
    let info = against_installed_runtime(check()?, base);
    if !info.update_available {
        bail!("Mandy v{} is already up to date", info.current_version);
    }

    let current_exe = std::env::current_exe().context("Locating current launcher executable")?;
    let install_dir = if !core_exe.as_os_str().is_empty() {
        core_exe
            .parent()
            .map(Path::to_owned)
            .or_else(|| current_exe.parent().map(Path::to_owned))
            .context("Could not determine Mandy install directory")?
    } else if cfg!(target_os = "linux") {
        base.join("bin")
    } else {
        current_exe
            .parent()
            .map(Path::to_owned)
            .context("Could not determine Mandy install directory")?
    };

    let client = http_client(Duration::from_secs(300))?;
    let temp = download_verified_zip(app, &client, &info, &install_dir, base)?;

    emit_progress(
        app,
        "installing",
        format!("Installing Mandy v{}…", info.latest_version),
        0,
        None,
    );
    let archive_file = temp.reopen().context("Reopening downloaded update archive")?;
    let (launcher_bytes, installed_mandy_exe) = apply_archive(archive_file, &install_dir)?;
    drop(temp);

    // Migrate saved launcher-config.json from legacy leonida.exe -> mandy.exe if applicable.
    if installed_mandy_exe {
        if let Ok(mut cfg) = Config::load(base)
            && crate::config::migrate_core_exe(&mut cfg.paths, Some(&install_dir))
        {
            let _ = cfg.save(base);
        }
        // Best-effort cleanup of stale leonida.exe when mandy.exe is now installed alongside it.
        let legacy = install_dir.join("leonida.exe");
        if legacy.is_file() && install_dir.join("mandy.exe").is_file() {
            let _ = fs::remove_file(&legacy);
        }
    }

    #[cfg(not(windows))]
    {
        let _ = launcher_bytes;
        #[cfg(target_os = "linux")]
        fs::write(base.join(RUNTIME_VERSION_FILE), &info.latest_version).context("Noting the installed version")?;
        if core_exe.as_os_str().is_empty()
            && install_dir.join("leonida.exe").is_file()
            && let Ok(mut cfg) = Config::load(base)
        {
            cfg.paths.leonida_exe = install_dir.join("leonida.exe");
            let _ = cfg.save(base);
        }
        emit_progress(
            app,
            "done",
            format!("Updated runtime files to v{}", info.latest_version),
            0,
            None,
        );
        return Ok(UpdateInfo { update_available: false, ..info });
    }

    #[cfg(windows)]
    {
        let mut relaunch_target = current_exe.clone();
        if let Some(new_launcher) = launcher_bytes {
            self_replace_executable(&current_exe, &new_launcher)?;
            let canonical_launcher = install_dir.join("mandy-launcher.exe");
            if canonical_launcher != current_exe {
                let _ = write_atomic_file(&canonical_launcher, &new_launcher);
                relaunch_target = canonical_launcher;
            }
        }

        emit_progress(
            app,
            "restarting",
            format!("Updated to v{} — restarting Mandy…", info.latest_version),
            0,
            None,
        );

        process::command(&relaunch_target)
            .spawn()
            .with_context(|| format!("Relaunching {}", relaunch_target.display()))?;
        app.exit(0);
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    #[cfg(target_os = "linux")]
    #[test]
    fn an_updated_runtime_is_not_offered_again() {
        let base = tempfile::tempdir().unwrap();
        let info = |latest: &str| UpdateInfo {
            current_version: "2.1.4".into(),
            latest_version: latest.into(),
            update_available: is_newer("2.1.4", latest),
            release_name: String::new(),
            release_url: String::new(),
            notes: String::new(),
            asset_url: None,
            asset_size: None,
            checksums_url: None,
        };
        assert!(against_installed_runtime(info("2.1.5"), base.path()).update_available);
        fs::write(base.path().join(RUNTIME_VERSION_FILE), "2.1.5").unwrap();
        let same = against_installed_runtime(info("2.1.5"), base.path());
        assert_eq!((same.current_version.as_str(), same.update_available), ("2.1.5", false));
        assert!(against_installed_runtime(info("2.1.6"), base.path()).update_available);
        fs::write(base.path().join(RUNTIME_VERSION_FILE), "2.1.3").unwrap();
        assert_eq!(against_installed_runtime(info("2.1.4"), base.path()).current_version, "2.1.4");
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

    #[test]
    fn visual_cpp_runtime_dlls_are_release_files() {
        for name in ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"] {
            assert_eq!(allowed_release_entry(name), Some(PathBuf::from(name)));
        }
        assert_eq!(allowed_release_entry("msvcp140_atomic_wait.dll"), None);
        assert_eq!(allowed_release_entry("bin/vcruntime140.dll"), None);
        assert_eq!(allowed_release_entry("pipeline-recipes.bin"), Some(PathBuf::from("pipeline-recipes.bin")));
    }

    /// One source for versions and checksums: every address the metadata are read from is on Mandy's GitHub repository.
    #[test]
    fn versions_and_checksums_come_from_mandys_github_repository_only() {
        assert_eq!(latest_api(), "https://api.github.com/repos/MandyFR/mandy/releases/latest");
        assert_eq!(tag_api("2.0.5"), "https://api.github.com/repos/MandyFR/mandy/releases/tags/v2.0.5");
        assert_eq!(latest_page(), "https://github.com/MandyFR/mandy/releases/latest");
        for url in [latest_api(), tag_api("2.0.5"), latest_page()] {
            assert!(allowed_update_url(&url), "{url}");
        }
        // The repository is named once: a renamed organisation is one line to change. So is the mirror.
        let code = include_str!("updater.rs");
        assert_eq!(code.matches(concat!("\"Mandy", "FR/mandy\"")).count(), 1);
        let code = &code[..code.find("mod tests {").unwrap()];
        assert_eq!(code.matches(concat!("https://clearfield", "swimming.com")).count(), 1);
    }

    /// GitHub's API gives `null` for a release without a title or notes: it still reads.
    #[test]
    fn a_github_release_with_null_fields_is_read() {
        let json = r#"{"tag_name": "v9.0.0", "name": null, "body": null, "html_url": "https://github.com/MandyFR/mandy/releases/tag/v9.0.0",
            "draft": false, "prerelease": false, "assets": [
            {"name": "mandy-win64.zip", "size": 123, "content_type": "application/zip",
             "browser_download_url": "https://github.com/MandyFR/mandy/releases/download/v9.0.0/mandy-win64.zip"},
            {"name": "SHA256SUMS.txt", "size": 82,
             "browser_download_url": "https://github.com/MandyFR/mandy/releases/download/v9.0.0/SHA256SUMS.txt"}]}"#;
        let fake = Table::new().with(&latest_api(), json.as_bytes());
        let info = release_info(&fake, &latest_api()).unwrap();
        assert_eq!((info.latest_version.as_str(), info.release_name.as_str(), info.notes.as_str()), ("9.0.0", "v9.0.0", ""));
        assert_eq!(info.asset_size, Some(123));
        assert!(info.update_available);
        assert!(info.asset_url.as_deref().is_some_and(allowed_update_url));
    }

    /// Answers from a table; an address in `down` fails as a host that cannot be reached, one in `broken` answers HTTP
    /// 503, one in `limited` HTTP 403, one in `cut` drops the connection halfway through its body. No network. Every address asked is noted.
    #[derive(Default)]
    struct Table {
        answers: std::collections::HashMap<String, Vec<u8>>,
        down: Vec<String>,
        broken: Vec<String>,
        limited: Vec<String>,
        cut: Vec<String>,
        slow: Vec<String>,
        asked: std::cell::RefCell<Vec<String>>,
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
        fn new() -> Self {
            Self::default()
        }

        fn with(mut self, url: &str, body: &[u8]) -> Self {
            self.answers.insert(url.to_owned(), body.to_vec());
            self
        }

        /// Everything asked of the mirror.
        fn asked_mirror(&self) -> Vec<String> {
            self.asked.borrow().iter().filter(|url| url.contains("clearfieldswimming")).cloned().collect()
        }

        /// How many times `url` was asked.
        fn times(&self, url: &str) -> usize {
            self.asked.borrow().iter().filter(|asked| *asked == url).count()
        }
    }

    impl Fetch for Table {
        fn open(&self, url: &str) -> Result<(Box<dyn Read>, Option<u64>)> {
            self.asked.borrow_mut().push(url.to_owned());
            ensure!(allowed_zip_url(url), "Refusing to connect to an unknown host: {url}");
            if self.down.iter().any(|d| d == url) {
                return Err(anyhow!("connection timed out").context(Unreachable("host".to_owned())));
            }
            if self.broken.iter().any(|d| d == url) {
                return Err(anyhow!("{url} returned HTTP 503 Service Unavailable").context(Unreachable("host".to_owned())));
            }
            if self.limited.iter().any(|d| d == url) {
                return Err(anyhow!("{url} returned HTTP 403 Forbidden").context(RateLimited("host".to_owned())));
            }
            let bytes = self.answers.get(url).ok_or_else(|| NotFound(url.to_owned()))?.clone();
            let len = bytes.len() as u64;
            if self.slow.iter().any(|c| c == url) {
                return Ok((Box::new(SlowReader(std::io::Cursor::new(bytes))), Some(len)));
            }
            if self.cut.iter().any(|c| c == url) {
                let half = bytes[..bytes.len() / 2].to_vec();
                return Ok((Box::new(CutReader(std::io::Cursor::new(half))), Some(len)));
            }
            Ok((Box::new(std::io::Cursor::new(bytes)), Some(len)))
        }
    }

    fn release_json(tag: &str) -> Vec<u8> {
        serde_json::json!({"tag_name": format!("v{tag}"), "assets": [
            {"name": "mandy-win64.zip", "browser_download_url": "https://github.com/MandyFR/mandy/releases/download/x/mandy-win64.zip"},
            {"name": "SHA256SUMS.txt", "browser_download_url": "https://github.com/MandyFR/mandy/releases/download/x/SHA256SUMS.txt"},
        ]})
        .to_string()
        .into_bytes()
    }

    /// A version the mirror alone announces is never offered: whatever GitHub does (an older release, no answer, a
    /// refusal, an HTTP 404, a release it describes badly), the mirror is not asked.
    #[test]
    fn a_version_the_mirror_alone_announces_is_never_offered() {
        let mirror = || {
            Table::new()
                .with("https://clearfieldswimming.com/api/v1/repos/leonida/mandy/releases/latest", &release_json("9.9.9"))
                .with("https://git.leonida.now/api/v1/repos/leonida/mandy/releases/latest", &release_json("9.9.9"))
        };
        let fake = mirror().with(&latest_api(), &release_json(CURRENT_VERSION));
        let info = check_with(&fake).unwrap();
        assert_eq!((info.latest_version.as_str(), info.update_available), (CURRENT_VERSION, false));
        assert_eq!(*fake.asked.borrow(), [latest_api()]);

        for github in ["down", "503", "403", "404", "not json"] {
            let mut fake = mirror();
            match github {
                "down" => fake.down.push(latest_api()),
                "503" => fake.broken.push(latest_api()),
                "403" => fake.limited.push(latest_api()),
                "404" => {}
                _ => fake = fake.with(&latest_api(), b"not json"),
            }
            let error = format!("{:#}", check_with(&fake).unwrap_err());
            assert_eq!(*fake.asked.borrow(), [latest_api()], "{github}");
            let code = match github {
                "down" | "503" => "[github-unreachable] GitHub cannot be reached",
                "403" => "[github-rate-limited] GitHub takes no more requests",
                _ => "",
            };
            assert!(error.starts_with(code) && error.contains("GitHub"), "{github}: {error}");
            assert_eq!(error.starts_with('['), !code.is_empty(), "{github}: {error}");
        }
    }

    /// One launch asks GitHub once: the start's check, a click and the install share the answer. A check that did not
    /// reach GitHub is made again; one GitHub refused is not, for a while.
    #[test]
    fn one_launch_asks_github_once() {
        let fake = Table::new().with(&latest_api(), &release_json("9.0.0"));
        let check = LaunchCheck::new();
        for _ in 0..3 {
            assert_eq!(check.check(&fake).unwrap().latest_version, "9.0.0");
        }
        assert_eq!(fake.times(&latest_api()), 1);
        // An install that failed: asked again (the release may have been replaced).
        check.forget_release();
        check.check(&fake).unwrap();
        assert_eq!(fake.times(&latest_api()), 2);

        let mut fake = Table::new().with(&latest_api(), &release_json("9.0.0"));
        fake.down.push(latest_api());
        let check = LaunchCheck::new();
        assert!(check.check(&fake).is_err());
        fake.down.clear();
        assert!(check.check(&fake).is_ok(), "back on line: a click checks again");

        let mut fake = Table::new().with(&latest_api(), &release_json("9.0.0"));
        fake.limited.push(latest_api());
        let check = LaunchCheck::new();
        for _ in 0..3 {
            let error = format!("{:#}", check.check(&fake).unwrap_err());
            assert!(error.starts_with("[github-rate-limited]") && error.contains("Try again later"), "{error}");
            check.forget_release();
        }
        assert_eq!(fake.times(&latest_api()), 1, "GitHub is left alone after a refusal");
        *check.0.lock().unwrap() = None;
        fake.limited.clear();
        assert!(check.check(&fake).is_ok());
    }

    /// The codes the front end knows (`src/lib/state/releaseError.ts`) are the ones sent.
    #[test]
    fn the_front_end_knows_the_codes_of_githubs_failures() {
        let front = include_str!("../../src/lib/state/releaseError.ts");
        for why in [NoMetadata::Unreachable, NoMetadata::RateLimited] {
            let text = why.to_string();
            let code = &text[1..text.find(']').unwrap()];
            assert!(front.contains(&format!("'{code}'")), "{code}");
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

    const MIRROR_ZIP: &str = "https://clearfieldswimming.com/leonida/mandy/releases/download/v9.0.0/mandy-win64.zip";
    const MIRROR_SUMS: &str = "https://clearfieldswimming.com/leonida/mandy/releases/download/v9.0.0/SHA256SUMS.txt";

    fn github_zip(tag: &str) -> String {
        format!("https://github.com/MandyFR/mandy/releases/download/v{tag}/mandy-win64.zip")
    }

    fn github_sums(tag: &str) -> String {
        format!("https://github.com/MandyFR/mandy/releases/download/v{tag}/SHA256SUMS.txt")
    }

    fn sums_of(zip: &[u8]) -> Vec<u8> {
        format!("{:x}  mandy-win64.zip\n", Sha256::digest(zip)).into_bytes()
    }

    /// GitHub with release v9.0.0: `github` as its zip and the SHA256SUMS.txt of `sums_for`. The mirror with the same
    /// tag: `mirror` as its zip, and a SHA256SUMS.txt and an API of its own that vouch for it.
    fn github_and_mirror(github: Option<&[u8]>, sums_for: &[u8], mirror: &[u8]) -> Table {
        let release = serde_json::json!({"tag_name": "v9.0.0", "name": null, "body": null, "assets": [
            {"name": "mandy-win64.zip", "browser_download_url": github_zip("9.0.0"), "size": sums_for.len()},
            {"name": "SHA256SUMS.txt", "browser_download_url": github_sums("9.0.0")},
        ]})
        .to_string();
        let theirs = serde_json::json!({"tag_name": "v9.0.0", "assets": [
            {"name": "mandy-win64.zip", "browser_download_url": MIRROR_ZIP},
            {"name": "SHA256SUMS.txt", "browser_download_url": MIRROR_SUMS},
        ]})
        .to_string();
        let table = Table::new()
            .with(&latest_api(), release.as_bytes())
            .with(&github_sums("9.0.0"), &sums_of(sums_for))
            .with("https://clearfieldswimming.com/api/v1/repos/leonida/mandy/releases/tags/v9.0.0", theirs.as_bytes())
            .with(MIRROR_ZIP, mirror)
            .with(MIRROR_SUMS, &sums_of(mirror));
        match github {
            Some(zip) => table.with(&github_zip("9.0.0"), zip),
            None => table,
        }
    }

    /// The check, then the download: the zip's bytes (or the error) and the lines that say where the files came from.
    fn update_through(fetch: &Table) -> (Result<Vec<u8>>, Vec<String>) {
        update_through_with(fetch, GITHUB_STALL)
    }

    fn update_through_with(fetch: &Table, github_stall: Stall) -> (Result<Vec<u8>>, Vec<String>) {
        let info = check_with(fetch).unwrap();
        let lines = std::cell::RefCell::new(Vec::new());
        let result = download_verified_zip_tuned(fetch, &info, None, &|stage, message, _, _| {
            if stage == SOURCE_STAGE {
                lines.borrow_mut().push(message);
            }
        }, github_stall)
        .map(|mut temp| {
            let mut bytes = Vec::new();
            temp.read_to_end(&mut bytes).unwrap();
            bytes
        });
        (result, lines.into_inner())
    }

    /// GitHub has the release: its zip and its SHA256SUMS.txt, the mirror is not asked, and the log says so.
    #[test]
    fn the_zip_comes_from_github() {
        let zip = b"release 9.0.0".as_slice();
        let fake = github_and_mirror(Some(zip), zip, zip);
        let (bytes, lines) = update_through(&fake);
        assert_eq!(bytes.unwrap(), zip);
        assert_eq!(*fake.asked.borrow(), [latest_api(), github_sums("9.0.0"), github_zip("9.0.0")]);
        assert!(lines.iter().any(|l| l == "SHA256SUMS.txt of v9.0.0 from GitHub"), "{lines:?}");
        assert!(lines.iter().any(|l| l.starts_with("mandy-win64.zip of v9.0.0 from GitHub,")), "{lines:?}");
    }

    /// GitHub's zip is missing, cannot be reached (a timeout, an HTTP 5xx), is refused or is cut halfway: the zip comes
    /// from the mirror, checked against GitHub's SHA256SUMS.txt. The zip is all the mirror is asked for.
    #[test]
    fn the_zip_alone_comes_from_the_mirror_when_github_fails() {
        let zip = b"release 9.0.0".as_slice();
        for failure in ["missing", "down", "503", "403", "cut"] {
            let mut fake = github_and_mirror((failure != "missing").then_some(zip), zip, zip);
            match failure {
                "down" => fake.down.push(github_zip("9.0.0")),
                "503" => fake.broken.push(github_zip("9.0.0")),
                "403" => fake.limited.push(github_zip("9.0.0")),
                "cut" => fake.cut.push(github_zip("9.0.0")),
                _ => {}
            }
            let (bytes, lines) = update_through(&fake);
            assert_eq!(bytes.unwrap(), zip, "{failure}");
            assert_eq!(fake.asked_mirror(), [MIRROR_ZIP], "{failure}");
            assert_eq!((fake.times(&github_zip("9.0.0")), fake.times(&github_sums("9.0.0"))), (1, 1), "{failure}");
            assert!(
                lines.iter().any(|l| l.starts_with("GitHub did not give mandy-win64.zip (")
                    && l.ends_with("): downloading it from the mirror instead")),
                "{failure}: {lines:?}"
            );
            assert!(
                lines.iter().any(|l| l == "mandy-win64.zip of v9.0.0 from the mirror, SHA-256 checked against the SHA256SUMS.txt of GitHub"),
                "{failure}: {lines:?}"
            );
        }
    }

    /// The mirror's zip is not the one GitHub's SHA256SUMS.txt names: refused, although the mirror's own SHA256SUMS.txt
    /// vouches for it, and that file is never read.
    #[test]
    fn a_mirror_zip_with_another_sum_is_refused() {
        let zip = b"release 9.0.0".as_slice();
        for github in [None, Some(b"a damaged zip".as_slice())] {
            let fake = github_and_mirror(github, zip, b"another zip");
            let error = update_through(&fake).0.unwrap_err().to_string();
            assert!(error.contains("SHA-256 mismatch for mandy-win64.zip from the mirror"), "{error}");
            assert_eq!(error.contains("SHA-256 mismatch for mandy-win64.zip from GitHub"), github.is_some(), "{error}");
            assert_eq!((fake.times(MIRROR_SUMS), fake.times(MIRROR_ZIP), fake.times(&github_zip("9.0.0"))), (0, 1, 1));
        }
    }

    /// Without GitHub's SHA256SUMS.txt (it cannot be reached, it is missing, the release does not list it, or it is said
    /// to be on the mirror) no zip is downloaded, and the mirror's SHA256SUMS.txt is not read.
    #[test]
    fn the_mirrors_checksums_are_never_read() {
        let zip = b"release 9.0.0".as_slice();
        for github in ["down", "missing", "unlisted", "elsewhere"] {
            let mut fake = github_and_mirror(Some(zip), zip, zip);
            let listed = |url: &str| {
                serde_json::json!({"tag_name": "v9.0.0", "assets": [
                    {"name": "mandy-win64.zip", "browser_download_url": github_zip("9.0.0")},
                    {"name": if url.is_empty() { "other.txt" } else { "SHA256SUMS.txt" }, "browser_download_url": url},
                ]})
                .to_string()
            };
            match github {
                "down" => fake.down.push(github_sums("9.0.0")),
                "missing" => {
                    fake.answers.remove(&github_sums("9.0.0"));
                }
                "unlisted" => fake = fake.with(&latest_api(), listed("").as_bytes()),
                _ => fake = fake.with(&latest_api(), listed(MIRROR_SUMS).as_bytes()),
            }
            let error = format!("{:#}", update_through(&fake).0.unwrap_err());
            assert_eq!(error.starts_with("[github-unreachable]"), github == "down", "{github}: {error}");
            assert_eq!(fake.asked_mirror(), [""; 0], "{github}");
            assert_eq!(fake.times(&github_zip("9.0.0")), 0, "{github}");
        }
        // Read as text, the way metadata and checksums are, an address of the mirror is refused before any connection.
        let real = HttpFetch(http_client(Duration::from_secs(5)).unwrap());
        for url in [MIRROR_SUMS, MIRROR_ZIP, "https://clearfieldswimming.com/api/v1/repos/leonida/mandy/releases/latest"] {
            for error in [Table::new().text(url, 1024).unwrap_err(), real.text(url, 1024).unwrap_err()] {
                assert!(error.to_string().contains("versions and checksums come from GitHub only"), "{error}");
            }
        }
    }

    /// GitHub sends the zip too slowly (under the rate for a whole window): it is given up and the zip comes from the
    /// mirror, which is not held to that rate. When the mirror fails, GitHub is taken again at its own pace. The window
    /// is shortened here (50 ms); a fast GitHub is kept with it.
    #[test]
    fn a_slow_github_gives_way_to_the_mirror_then_is_waited_for() {
        let zip = b"release 9.0.0".as_slice();
        let short = Stall { window: Duration::from_millis(50), min_bytes: 1000 };
        let mut fake = github_and_mirror(Some(zip), zip, zip);
        fake.slow.push(github_zip("9.0.0"));
        fake.slow.push(MIRROR_ZIP.to_owned());
        let (bytes, lines) = update_through_with(&fake, short);
        assert_eq!(bytes.unwrap(), zip);
        assert!(lines.iter().any(|l| l.contains("GitHub sent") && l.contains("given up")), "{lines:?}");
        assert!(lines.iter().any(|l| l.starts_with("mandy-win64.zip of v9.0.0 from the mirror,")), "{lines:?}");

        // The mirror serves another zip, or does not answer.
        for down in [false, true] {
            let mut fake = github_and_mirror(Some(zip), zip, b"another zip");
            fake.slow.push(github_zip("9.0.0"));
            if down {
                fake.down.push(MIRROR_ZIP.to_owned());
            }
            let (bytes, lines) = update_through_with(&fake, short);
            assert_eq!(bytes.unwrap(), zip);
            assert_eq!((fake.times(&github_zip("9.0.0")), fake.times(MIRROR_ZIP)), (2, 1));
            assert!(lines.iter().any(|l| l.starts_with("mandy-win64.zip of v9.0.0 from GitHub,")), "{lines:?}");
        }

        let fake = github_and_mirror(Some(zip), zip, zip);
        assert_eq!(update_through_with(&fake, short).0.unwrap(), zip);
        assert_eq!(fake.asked_mirror(), [""; 0]);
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
    fn allowed_hosts_are_githubs_release_hosts_only() {
        for url in [
            "https://git.leonida.now/leonida/mandy/releases/download/v0.2.0/mandy-win64.zip",
            "https://clearfieldswimming.com/attachments/0b5a598c-ceb8-453a-b96b-795148bcf850",
            "https://clearfieldswimming.com.evil.example/x.zip",
            "https://git.gtahub.st/attachments/x",
            "https://evil.example.com/mandy-win64.zip",
            MIRROR_ZIP,
            MIRROR_SUMS,
        ] {
            assert!(!allowed_update_url(url), "{url}");
        }
        // Its API, its release downloads and the two hosts they redirect to.
        for url in [
            "https://api.github.com/repos/MandyFR/mandy/releases/latest",
            "https://github.com/MandyFR/mandy/releases/download/v2.0.5/mandy-win64.zip",
            "https://objects.githubusercontent.com/github-production-release-asset/1/2?X-Amz-Signature=x",
            "https://release-assets.githubusercontent.com/github-production-release-asset/1/2?sp=r&sig=x",
        ] {
            assert!(allowed_update_url(url) && allowed_zip_url(url), "{url}");
        }
        // Nothing else of GitHub, no look-alike, no http, no port number, no user part.
        for url in [
            "https://github.com.evil.example/MandyFR/mandy/releases/download/v1/mandy-win64.zip",
            "https://evilgithub.com/MandyFR/mandy/releases/download/v1/mandy-win64.zip",
            "https://api.github.com.evil.example/repos/x",
            "https://evil.objects.githubusercontent.com/x",
            "https://raw.githubusercontent.com/MandyFR/mandy/main/mandy-win64.zip",
            "https://codeload.github.com/MandyFR/mandy/zip/refs/heads/main",
            "https://gist.github.com/x",
            "https://mandyfr.github.io/mandy-win64.zip",
            "http://github.com/MandyFR/mandy",
            "https://github.com:8443/MandyFR/mandy",
            "https://github.com@evil.example/x.zip",
            "https://evil.example?github.com/x",
            "https://evil.example#github.com/x",
            "https://GITHUB.COM.evil.example/x",
        ] {
            assert!(!allowed_update_url(url), "{url}");
        }
    }

    /// Of the mirror, a release's mandy-win64.zip and nothing else.
    #[test]
    fn the_mirror_gives_the_zip_and_nothing_else() {
        assert!(allowed_mirror_zip(MIRROR_ZIP) && allowed_zip_url(MIRROR_ZIP));
        for url in [
            MIRROR_SUMS,
            "https://clearfieldswimming.com/",
            "https://clearfieldswimming.com/api/v1/repos/leonida/mandy/releases/latest",
            "https://clearfieldswimming.com/leonida/mandy/releases",
            "https://clearfieldswimming.com/attachments/0b5a598c-ceb8-453a-b96b-795148bcf850",
            "https://clearfieldswimming.com/someone/mandy/releases/download/v9.0.0/mandy-win64.zip",
            "https://clearfieldswimming.com/leonida/mandy/releases/download/v9.0.0/Mandy.exe",
            "https://clearfieldswimming.com/leonida/mandy/releases/download/v9.0.0/x/mandy-win64.zip",
            "https://clearfieldswimming.com/leonida/mandy/releases/download/../mandy-win64.zip",
            "https://clearfieldswimming.com/leonida/mandy/releases/download/x?y/mandy-win64.zip",
            "https://clearfieldswimming.com/leonida/mandy/releases/download//mandy-win64.zip",
            "http://clearfieldswimming.com/leonida/mandy/releases/download/v9.0.0/mandy-win64.zip",
            "https://git.leonida.now/leonida/mandy/releases/download/v9.0.0/mandy-win64.zip",
        ] {
            assert!(!allowed_zip_url(url), "{url}");
        }
    }

    /// On GitHub, only Mandy's repository: another repository's releases, Mandy's other pages and any way out of the
    /// release folders are refused. The two download hosts are taken whole (signed paths).
    #[test]
    fn github_addresses_are_mandys_repository_only() {
        for url in [
            "https://github.com/MandyFR/mandy/releases/latest",
            "https://github.com/MandyFR/mandy/releases/download/v2.0.5-rc.1/SHA256SUMS.txt",
            "https://api.github.com/repos/MandyFR/mandy/releases/tags/v2.0.5",
            "https://api.github.com/repos/MandyFR/mandy/releases/latest?per_page=1",
        ] {
            assert!(allowed_update_url(url), "{url}");
        }
        for url in [
            // Another repository, of another owner or of the same one.
            "https://github.com/someone/mandy/releases/download/v2.0.5/mandy-win64.zip",
            "https://github.com/MandyFR/other/releases/download/v2.0.5/mandy-win64.zip",
            "https://github.com/MandyFR/mandy-fork/releases/download/v2.0.5/mandy-win64.zip",
            "https://github.com/MandyFR/mandyx/releases/latest",
            "https://api.github.com/repos/someone/mandy/releases/latest",
            "https://api.github.com/repos/MandyFR/mandy-fork/releases/latest",
            // Mandy's repository, but not its releases.
            "https://github.com/MandyFR/mandy",
            "https://github.com/MandyFR/mandy/archive/refs/heads/main.zip",
            "https://github.com/MandyFR/mandy/releases/tag/v2.0.5",
            "https://github.com/MandyFR/mandy/releases/latestx",
            "https://api.github.com/repos/MandyFR/mandy",
            "https://api.github.com/repos/MandyFR/mandy/contents/x",
            "https://api.github.com/user",
            "https://github.com/?/MandyFR/mandy/releases/download/x",
            // A way out of the release folders.
            "https://github.com/MandyFR/mandy/releases/download/../../../someone/mandy/releases/download/v1/x.zip",
            "https://github.com/MandyFR/mandy/releases/download/%2e%2e/%2E%2E/x.zip",
            "https://github.com/MandyFR/mandy/releases/download/v1%2f..%2fx.zip",
            "https://github.com/MandyFR/mandy/releases/download/v1\\..\\x.zip",
            "https://api.github.com/repos/MandyFR/mandy/releases/../../someone/mandy/releases/latest",
        ] {
            assert!(!allowed_update_url(url), "{url}");
        }
        for url in [
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/123/456?X-Amz-Signature=x",
            "https://release-assets.githubusercontent.com/github-production-release-asset/123/456?sp=r&sig=x",
        ] {
            assert!(allowed_update_url(url), "{url}");
        }
    }

    /// reqwest counts the start address among the earlier ones: the n-th redirect comes with n. Five are followed, not a
    /// sixth.
    #[test]
    fn five_redirects_are_followed_and_not_six() {
        let (from, to) = (github_zip("9.0.0"), "https://release-assets.githubusercontent.com/x");
        for previous in 1..=MAX_REDIRECTS {
            assert_eq!(may_redirect(&from, previous, to), Ok(()), "redirect {previous}");
        }
        assert!(may_redirect(&from, MAX_REDIRECTS + 1, to).unwrap_err().contains("too many redirects"));
        // A request stays on its side: GitHub's never goes to the mirror, the mirror's only to a zip of its own.
        for (from, to) in [
            (from.as_str(), "https://github.com/someone/mandy/releases/download/v1/x.zip"),
            (from.as_str(), MIRROR_ZIP),
            (latest_api().as_str(), MIRROR_ZIP),
            (github_sums("9.0.0").as_str(), MIRROR_SUMS),
            (MIRROR_ZIP, MIRROR_SUMS),
            (MIRROR_ZIP, "https://evil.example/mandy-win64.zip"),
            (MIRROR_ZIP, github_zip("9.0.0").as_str()),
        ] {
            assert!(may_redirect(from, 1, to).unwrap_err().contains("unknown host"), "{from} -> {to}");
        }
        assert_eq!(MAX_REDIRECTS, 5);
    }

    /// The real client: a redirect to a host [`allowed_update_url`] refuses is not followed, and the start address is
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
        assert!(text.contains("unknown host") && text.contains("github.com.evil.example"), "{text}");
        server.join().unwrap();
        // HttpFetch checks the address it starts from as well, before any connection.
        let fetch = HttpFetch(http_client(Duration::from_secs(5)).unwrap());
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
        // No replacement shaders since 2.1.0: the game reads none unless it is told to.
        assert!(!script.contains("shader-replace/"), "the release holds no shader-replace");
        assert!(script.contains("\"$hash  $AssetName`n\""), "SHA256SUMS.txt line");
        let line = format!("{}  {ASSET_NAME}\n", "ab".repeat(32));
        assert_eq!(parse_checksum(&line, ASSET_NAME), Some("ab".repeat(32)));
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
            assert_eq!(allowed_release_entry(&name), Some(PathBuf::from(&name)), "{name}");
            names.push(name);
        }
        for required in ["mandy-launcher.exe", "leonida.exe", "pipeline-recipes.bin"] {
            assert!(names.iter().any(|n| n == required), "{required} missing: {names:?}");
        }
        assert!(!names.iter().any(|n| n.eq_ignore_ascii_case("mandy.exe")), "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with("shader-replace/")), "{names:?}");

        let install = tempfile::tempdir().unwrap();
        let (launcher, installed_mandy_exe) = apply_archive(File::open(&zip_path).unwrap(), install.path()).unwrap();
        assert!(launcher.is_some(), "the launcher is replaced");
        assert!(!installed_mandy_exe, "mandy.exe would make the updater delete leonida.exe");
        assert!(install.path().join("leonida.exe").is_file());
        assert!(install.path().join("pipeline-recipes.bin").is_file());
        println!("accepted: {names:?}, sha256 {expected}");
    }

    /// Network: `cargo test -- --ignored github_release_is_usable`.
    #[test]
    #[ignore]
    fn github_release_is_usable() {
        let info = check().expect("GitHub answers");
        assert!(info.asset_url.as_deref().is_some_and(allowed_update_url));
        assert!(info.checksums_url.as_deref().is_some_and(allowed_update_url));
        println!("GitHub latest v{} {:?}", info.latest_version, info.asset_url);
        // Its zip downloads and matches, and so does the mirror's when the mirror has it.
        let fetch = HttpFetch(http_client(Duration::from_secs(300)).unwrap());
        let sums = fetch.text(info.checksums_url.as_deref().unwrap(), 1024 * 1024).unwrap();
        let expected = parse_checksum(&sums, ASSET_NAME).unwrap();
        download_zip_from(&fetch, &info, ZipHost::GitHub, &expected, None, &|_, _, _, _| {}, Some(GITHUB_STALL)).unwrap();
        let mirror = download_zip_from(&fetch, &info, ZipHost::Mirror, &expected, None, &|_, _, _, _| {}, None);
        println!("mirror: {:?}", mirror.map(|_| "same zip").map_err(|e| format!("{e:#}")));
    }
}
