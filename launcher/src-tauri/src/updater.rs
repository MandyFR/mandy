use std::{
    cmp::Ordering,
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tempfile::NamedTempFile;
use zip::ZipArchive;

use crate::{config::Config, process};

/// Where releases are published: Mandy's Forgejo, and nowhere else. There is no second host to fall back on: a
/// repository of the same name on another forge is not ours, and the launcher would install what it serves.
/// When the Forgejo cannot be reached, the check fails and nothing is installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Mirror,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::Mirror => "Mandy's Forgejo",
        }
    }

    /// The latest release: what the updater offers, and what a standalone launcher installs when its own release is gone.
    pub(crate) fn latest_api(self) -> String {
        match self {
            Source::Mirror => "https://clearfieldswimming.com/api/v1/repos/leonida/mandy/releases/latest".to_owned(),
        }
    }

    /// The release of one tag (`v2.0.0`), whatever the latest is: a standalone launcher installs its own version (the
    /// latest only when that release is gone, see `selfinstall::resolve_release`).
    pub(crate) fn tag_api(self, version: &str) -> String {
        match self {
            Source::Mirror => format!("https://clearfieldswimming.com/api/v1/repos/leonida/mandy/releases/tags/v{version}"),
        }
    }

    fn latest_page(self) -> String {
        match self {
            Source::Mirror => "https://clearfieldswimming.com/leonida/mandy/releases/latest".to_owned(),
        }
    }
}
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
    /// Which release host this came from (always "Mandy's Forgejo").
    pub source: String,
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

/// An answer of HTTP 404 from the forge: the release (or file) is not there. Told apart from a connection that fails.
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

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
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

fn allowed_update_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or("");
    matches!(
        host,
        // Mandy's Forgejo and its old name only: no other forge serves Mandy's releases.
        "clearfieldswimming.com" | "git.leonida.now"
    )
}

pub(crate) fn http_client(timeout: Duration) -> Result<Client> {
    Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(timeout)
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
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

/// The latest release, from Mandy's Forgejo only (see [`Source`]).
pub fn check() -> Result<UpdateInfo> {
    check_source(Source::Mirror)
        .map_err(|mirror| anyhow!("Could not check for updates: Mandy's Forgejo cannot be reached ({mirror:#}). Try again later."))
}

fn check_source(source: Source) -> Result<UpdateInfo> {
    let client = http_client(Duration::from_secs(20))?;
    release_info(&HttpFetch(client), source, &source.latest_api())
}

/// What one release (the JSON of Forgejo's release API at `url`) offers, read through `fetch`.
pub(crate) fn release_info(fetch: &dyn Fetch, source: Source, url: &str) -> Result<UpdateInfo> {
    let name = source.name();
    let body = fetch
        .text(url, 4 * 1024 * 1024)
        .with_context(|| format!("Checking {name} for Mandy releases"))?;
    let release: GitHubRelease = serde_json::from_str(&body)
        .with_context(|| format!("Parsing the {name} release metadata"))?;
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
            source.latest_page()
        } else {
            release.html_url
        },
        notes: release.body,
        asset_url: asset.map(|a| a.browser_download_url.clone()),
        asset_size: asset.map(|a| a.size),
        checksums_url: checksums.map(|a| a.browser_download_url.clone()),
        source: name.to_owned(),
    })
}

/// Reads a URL: HTTP through reqwest in the launcher, a table of answers in the tests (no network).
pub(crate) trait Fetch {
    /// The body as a stream, and its length when the server says it. An answer that is not a success is an error.
    fn open(&self, url: &str) -> Result<(Box<dyn Read>, Option<u64>)>;

    /// The body as text, at most `limit` bytes.
    fn text(&self, url: &str, limit: u64) -> Result<String> {
        let (reader, _) = self.open(url)?;
        let mut bytes = Vec::new();
        reader.take(limit + 1).read_to_end(&mut bytes).with_context(|| format!("Reading {url}"))?;
        ensure!(bytes.len() as u64 <= limit, "The answer of {url} is too large");
        String::from_utf8(bytes).with_context(|| format!("Reading {url}"))
    }
}

pub(crate) struct HttpFetch(pub(crate) Client);

impl Fetch for HttpFetch {
    fn open(&self, url: &str) -> Result<(Box<dyn Read>, Option<u64>)> {
        let response = self
            .0
            .get(url)
            .header("Accept", "application/json, application/octet-stream, */*")
            .send()
            .with_context(|| format!("Connecting to {url}"))?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(NotFound(url.to_owned()).into());
        }
        ensure!(response.status().is_success(), "{url} returned HTTP {}", response.status());
        let length = response.content_length();
        Ok((Box::new(response), length))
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

fn download_verified_zip(
    app: &AppHandle,
    client: &Client,
    info: &UpdateInfo,
    dir: &Path,
) -> Result<NamedTempFile> {
    download_verified_zip_with(&HttpFetch(client.clone()), info, Some(dir), &|stage, message, bytes, total| {
        emit_progress(app, stage, message, bytes, total)
    })
}

/// Downloads the release's mandy-win64.zip and SHA256SUMS.txt from Mandy's Forgejo only, within the size limits, and
/// gives the zip only when its SHA-256 is the one SHA256SUMS.txt names; the temporary file goes otherwise. `dir` is
/// where the temporary file is made (the system's temporary folder when absent or not writable).
pub(crate) fn download_verified_zip_with(
    fetch: &dyn Fetch,
    info: &UpdateInfo,
    dir: Option<&Path>,
    progress: Progress<'_>,
) -> Result<NamedTempFile> {
    let asset_url = info
        .asset_url
        .as_deref()
        .context("Release is missing mandy-win64.zip")?;
    ensure!(
        allowed_update_url(asset_url),
        "Refusing download from an unknown host"
    );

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
        format!("Fetching checksums for v{}…", info.latest_version),
        0,
        info.asset_size,
    );
    let sums_text = fetch
        .text(checksums_url, 1024 * 1024)
        .context("Downloading SHA256SUMS.txt")?;
    let expected_hash = parse_checksum(&sums_text, ASSET_NAME)
        .with_context(|| format!("SHA256SUMS.txt did not contain a SHA-256 entry for {ASSET_NAME}"))?;

    progress(
        "downloading",
        format!("Downloading Mandy v{}…", info.latest_version),
        0,
        info.asset_size,
    );
    let (mut response, length) = fetch.open(asset_url).context("Downloading mandy-win64.zip")?;
    let total = length.or(info.asset_size);
    if let Some(len) = total {
        ensure!(len <= MAX_RELEASE_ZIP, "Update archive exceeds size limit");
    }

    let mut temp = dir
        .map(NamedTempFile::new_in)
        .unwrap_or_else(NamedTempFile::new)
        .or_else(|_| NamedTempFile::new())
        .context("Creating temporary download file")?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut downloaded = 0u64;
    let mut last_emit = Instant::now();
    loop {
        let n = response
            .read(&mut buffer)
            .context("Reading update archive")?;
        if n == 0 {
            break;
        }
        downloaded += n as u64;
        ensure!(
            downloaded <= MAX_RELEASE_ZIP,
            "Update archive exceeded size limit"
        );
        hasher.update(&buffer[..n]);
        temp.write_all(&buffer[..n])
            .context("Writing update archive")?;
        if last_emit.elapsed() >= Duration::from_millis(100) {
            progress(
                "downloading",
                format!("Downloading Mandy v{}…", info.latest_version),
                downloaded,
                total,
            );
            last_emit = Instant::now();
        }
    }
    temp.flush().context("Flushing update archive")?;
    temp.as_file_mut().seek(SeekFrom::Start(0))?;

    progress(
        "verifying",
        "Verifying SHA-256 checksum…".to_owned(),
        downloaded,
        total,
    );
    let actual_hash = format!("{:x}", hasher.finalize());
    ensure!(
        actual_hash.eq_ignore_ascii_case(&expected_hash),
        "SHA-256 mismatch for {ASSET_NAME}: expected {expected_hash}, got {actual_hash}"
    );

    Ok(temp)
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
            if dest.exists() {
                fs::remove_file(dest).with_context(|| {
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
    // before touching shader-replace/ or the launcher executable.
    entries.sort_by_key(|(rel, _)| if rel == Path::new("mandy.exe") { 0 } else { 1 });

    for (rel, bytes) in entries {
        let dest = install_dir.join(&rel);
        write_atomic_file(&dest, &bytes)?;
    }

    Ok((launcher, installed_mandy_exe))
}

/// Download, SHA-256 verify, extract, self-replace, and relaunch Mandy from the latest release on Mandy's Forgejo.
pub fn install_and_restart(app: &AppHandle, base: &Path, core_exe: &Path) -> Result<UpdateInfo> {
    let info = check()?;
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
    } else {
        current_exe
            .parent()
            .map(Path::to_owned)
            .context("Could not determine Mandy install directory")?
    };

    let client = http_client(Duration::from_secs(300))?;
    let temp = download_verified_zip(app, &client, &info, &install_dir)?;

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

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    #[test]
    fn semver_ordering_handles_v_prefix_and_prereleases() {
        assert!(is_newer("0.1.1", "0.2.0"));
        assert!(is_newer("0.1.1", "v0.2.0"));
        assert!(is_newer("0.2.9", "0.2.10"));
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

    #[test]
    fn releases_come_from_mandys_forgejo_only() {
        // One host: a repository of the same name elsewhere is not ours, and the launcher would install it.
        for url in [Source::Mirror.latest_api(), Source::Mirror.latest_page()] {
            assert!(url.starts_with("https://clearfieldswimming.com/"), "{url}");
        }
        let source = include_str!("updater.rs");
        assert!(!source.contains(concat!("api.git", "hub.com")), "a second release host came back");
        assert!(!source.contains(concat!("https://git", "hub.com/")), "a second release host came back");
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
    fn allowed_hosts_are_mandys_forgejo_only() {
        assert!(allowed_update_url(
            "https://git.leonida.now/leonida/mandy/releases/download/v0.2.0/mandy-win64.zip"
        ));
        // Another forge's download hosts are refused, even over https.
        assert!(!allowed_update_url(concat!("https://objects.git", "hubusercontent.com/abc/mandy-win64.zip")));
        assert!(!allowed_update_url(concat!("https://git", "hub.com/leonida/mandy/releases/download/v1/mandy-win64.zip")));
        assert!(!allowed_update_url(concat!("http://git", "hub.com/leonida/mandy")));
        assert!(allowed_update_url(
            "https://clearfieldswimming.com/attachments/0b5a598c-ceb8-453a-b96b-795148bcf850"
        ));
        assert!(!allowed_update_url("https://clearfieldswimming.com.evil.example/x.zip"));
        assert!(!allowed_update_url("https://git.gtahub.st/attachments/x"));
        assert!(!allowed_update_url("https://evil.example.com/mandy-win64.zip"));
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

        let install = tempfile::tempdir().unwrap();
        let (launcher, installed_mandy_exe) = apply_archive(File::open(&zip_path).unwrap(), install.path()).unwrap();
        assert!(launcher.is_some(), "the launcher is replaced");
        assert!(!installed_mandy_exe, "mandy.exe would make the updater delete leonida.exe");
        assert!(install.path().join("leonida.exe").is_file());
        assert!(install.path().join("pipeline-recipes.bin").is_file());
        println!("accepted: {names:?}, sha256 {expected}");
    }

    /// Network: `cargo test -- --ignored mirror_release_is_usable`.
    #[test]
    #[ignore]
    fn mirror_release_is_usable() {
        let info = check_source(Source::Mirror).expect("mirror answers");
        assert_eq!(info.source, "Mandy's Forgejo");
        assert!(info.asset_url.as_deref().is_some_and(allowed_update_url));
        assert!(info.checksums_url.as_deref().is_some_and(allowed_update_url));
        println!("mirror latest v{} {:?}", info.latest_version, info.asset_url);
    }
}
