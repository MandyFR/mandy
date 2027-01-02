//! How a source the player added is asked: by https alone, under the launcher's name, one request after the other, and only what the site's robots.txt
//! lets programs read. A site that wants a person, or fewer requests, is left alone; nothing here tries to get past either. No address, and no name that
//! leads there, is asked in the player's own network.
//!
//! Adapted from a GPL-3.0-or-later launcher (docs/credits.md).

use std::{
    collections::HashMap,
    fmt,
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use reqwest::{
    StatusCode, Url,
    blocking::{Client, Response},
    dns::{Addrs, Name, Resolve, Resolving},
    header::{self, HeaderMap},
    redirect::Policy,
};

use super::robots::Robots;

pub const GITHUB_API: &str = "https://api.github.com/";

const MOST_PAGE: u64 = 8 * 1024 * 1024;
const MOST_ROBOTS: u64 = 512 * 1024;
const MOST_REDIRECTS: usize = 5;
const TIMEOUT: Duration = Duration::from_secs(20);
const FILE_TIMEOUT: Duration = Duration::from_secs(3600);
/// Between two requests to a site, unless its robots.txt wants more.
const PAUSE: Duration = Duration::from_millis(700);
/// A site that wants a longer wait than this is said to be busy.
const LONGEST_WAIT: Duration = Duration::from_secs(20);
const ROBOTS_AGE: Duration = Duration::from_secs(3600);

const ADDRESS: &str = "[source-address] Not an https address of a site";
const OWN: &str = "[source-address] The address is in the player's own network";
const BUSY: &str = "[source-busy] The site wants fewer requests";
const PERSON: &str = "[source-person] The site gives this to people in a browser only";
const ROBOTS: &str = "[source-robots] The site's robots.txt asks programs not to read this";

/// Whether an address is this PC's or of the network it is in.
fn is_own(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            // 0.0.0.0/8 is this network, 100.64.0.0/10 the provider's own, 240.0.0.0/4 nobody's.
            a == 0
                || a >= 240
                || (a == 100 && b & 0xC0 == 64)
                || ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_multicast()
        }
        IpAddr::V6(ip) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || ip.is_multicast()
                || ipv4_inside(ip).is_some_and(|ip| is_own(IpAddr::V4(ip)))
        }
    }
}

/// The IPv4 address an IPv6 one leads to: mapped (`::ffff:0:0/96`), by NAT64 (`64:ff9b::/96`) or by 6to4 (`2002::/16`).
fn ipv4_inside(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let from = |high: u16, low: u16| Ipv4Addr::from((u32::from(high) << 16) | u32::from(low));
    match ip.segments() {
        [0x64, 0xFF9B, 0, 0, 0, 0, high, low] | [0x2002, high, low, ..] => Some(from(high, low)),
        _ => ip.to_ipv4_mapped(),
    }
}

#[derive(Debug)]
struct OwnNetwork;

impl fmt::Display for OwnNetwork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(OWN)
    }
}

impl std::error::Error for OwnNetwork {}

/// Looks names up for the client, which connects to these addresses and no others: a name that is checked and then leads elsewhere gets nowhere.
struct Names;

impl Resolve for Names {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let look_up = move || (name.as_str(), 0).to_socket_addrs().map(Vec::from_iter);
            let found: Vec<SocketAddr> = tauri::async_runtime::spawn_blocking(look_up).await??;
            let kept: Vec<SocketAddr> = found.iter().copied().filter(|at| !is_own(at.ip())).collect();
            if kept.is_empty() && !found.is_empty() {
                return Err(OwnNetwork.into());
            }
            Ok(Box::new(kept.into_iter()) as Addrs)
        })
    }
}

/// A source's address as the player typed it.
pub fn typed(text: &str) -> Result<Url> {
    let text = text.trim();
    let full = if text.contains("://") { text.to_owned() } else { format!("https://{text}") };
    let mut url = Url::parse(&full).ok().context(ADDRESS)?;
    url.set_fragment(None);
    check(&url)?;
    Ok(url)
}

/// An address the launcher asks: https, a site's, without a password in it.
pub fn check(url: &Url) -> Result<()> {
    ensure!(url.scheme() == "https" && url.username().is_empty() && url.password().is_none(), ADDRESS);
    let host = url.host_str().context(ADDRESS)?;
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        ensure!(!is_own(ip), OWN);
        return Ok(());
    }
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    ensure!(name != "localhost" && !name.ends_with(".localhost"), OWN);
    ensure!(name.contains('.'), ADDRESS);
    Ok(())
}

/// Per site: when the next request may start.
static NEXT: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

type Known = HashMap<String, (Instant, Arc<Robots>)>;
static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn take_turn(site: &str, pause: Duration) -> Result<()> {
    let wait = {
        let mut next = held(&NEXT);
        let now = Instant::now();
        let next = next.get_or_insert_default().entry(site.to_owned()).or_insert(now);
        let at = (*next).max(now);
        ensure!(at - now <= LONGEST_WAIT, BUSY);
        *next = at + pause;
        at - now
    };
    thread::sleep(wait);
    Ok(())
}

fn leave_alone(site: &str, time: Duration) {
    held(&NEXT).get_or_insert_default().insert(site.to_owned(), Instant::now() + time);
}

pub struct Net {
    client: Client,
    files: Client,
    /// A test's own server is on this PC, and has no certificate.
    #[cfg(test)]
    here: bool,
}

impl Net {
    pub fn new() -> Result<Self> {
        let build = |timeout: Duration| {
            Client::builder()
                .user_agent(crate::updater::user_agent())
                .connect_timeout(Duration::from_secs(10))
                .timeout(timeout)
                // (Each step of a redirect is checked like the first.)
                .redirect(Policy::none())
                .no_proxy()
                .dns_resolver(Arc::new(Names))
                .build()
        };
        Ok(Self {
            client: build(TIMEOUT)?,
            files: build(FILE_TIMEOUT)?,
            #[cfg(test)]
            here: false,
        })
    }

    #[cfg(test)]
    pub fn of_a_test() -> Self {
        Self { here: true, ..Self::new().unwrap() }
    }

    pub fn check(&self, url: &Url) -> Result<()> {
        #[cfg(test)]
        if self.here && url.host_str() == Some("127.0.0.1") {
            return Ok(());
        }
        check(url)
    }

    /// A page, and the address it was found at in the end.
    pub fn page(&self, url: &Url) -> Result<(Url, String)> {
        let accept = "application/json, application/atom+xml, application/rss+xml, application/xml;q=0.9, */*;q=0.5";
        let (url, response) = self.ask(&self.client, url, accept)?;
        let body = read_all(response, MOST_PAGE)?;
        Ok((url, String::from_utf8_lossy(&body).into_owned()))
    }

    /// Downloads a file of at most `most` bytes into `out`.
    pub fn file(&self, url: &Url, out: &mut impl Write, most: u64, shown: &mut dyn FnMut(u64, Option<u64>)) -> Result<()> {
        let (_, mut response) = self.ask(&self.files, url, "application/octet-stream")?;
        let page = head_of(response.headers(), header::CONTENT_TYPE.as_str()).is_some_and(|kind| kind.to_ascii_lowercase().starts_with("text/html"));
        ensure!(!page, PERSON);
        let total = response.content_length();
        ensure!(total.is_none_or(|total| total <= most), "[source-big] The file is larger than the launcher takes");
        let (mut done, mut buffer) = (0_u64, vec![0; 128 * 1024]);
        loop {
            let read = response.read(&mut buffer).context("Downloading the file")?;
            if read == 0 {
                break;
            }
            done += read as u64;
            ensure!(done <= most, "[source-big] The file is larger than the launcher takes");
            out.write_all(&buffer[..read])?;
            shown(done, total);
        }
        ensure!(total.is_none_or(|total| total == done), "[offline] The download ended early");
        Ok(())
    }

    /// Asks, and follows where it is sent, by the same rules each time.
    fn ask(&self, client: &Client, url: &Url, accept: &str) -> Result<(Url, Response)> {
        let mut url = url.clone();
        for _ in 0..=MOST_REDIRECTS {
            self.check(&url)?;
            let site = url.origin().ascii_serialization();
            // (GitHub's interface is made for programs; robots.txt is about pages.)
            let mut pause = PAUSE;
            if !url.as_str().starts_with(GITHUB_API) {
                let robots = self.robots(&url, &site)?;
                ensure!(robots.allows(&url), ROBOTS);
                pause = robots.pause.unwrap_or(PAUSE).max(PAUSE);
            }
            #[cfg(test)]
            if self.here {
                pause = Duration::ZERO;
            }
            take_turn(&site, pause)?;
            let response = client.get(url.clone()).header(header::ACCEPT, accept).send().map_err(unanswered)?;
            if response.status().is_redirection() {
                url = sent_to(&url, &response).with_context(|| format!("The site answered {}", response.status()))?;
                continue;
            }
            judge(&site, response.status(), response.headers())?;
            return Ok((url, response));
        }
        bail!("The site sends the request in circles")
    }

    /// The rules of a site, asked for once an hour.
    fn robots(&self, url: &Url, site: &str) -> Result<Arc<Robots>> {
        if let Some((at, robots)) = held(&KNOWN).get_or_insert_default().get(site)
            && at.elapsed() < ROBOTS_AGE
        {
            return Ok(robots.clone());
        }
        let mut place = url.join("/robots.txt")?;
        let mut robots = Robots::default();
        for _ in 0..=MOST_REDIRECTS {
            self.check(&place)?;
            take_turn(&place.origin().ascii_serialization(), Duration::ZERO)?;
            let response = self.client.get(place.clone()).send().map_err(unanswered)?;
            let status = response.status();
            if let Some(next) = sent_to(&place, &response).filter(|_| status.is_redirection()) {
                place = next;
                continue;
            }
            // (RFC 9309: a site with trouble may have rules; one without the file has none.)
            if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
                judge(site, status, response.headers())?;
            }
            if status.is_success() {
                robots = Robots::parse(&String::from_utf8_lossy(&read_all(response, MOST_ROBOTS)?));
            }
            break;
        }
        let robots = Arc::new(robots);
        held(&KNOWN).get_or_insert_default().insert(site.to_owned(), (Instant::now(), robots.clone()));
        Ok(robots)
    }
}

fn sent_to(from: &Url, response: &Response) -> Option<Url> {
    from.join(response.headers().get(header::LOCATION)?.to_str().ok()?).ok()
}

fn head_of(headers: &HeaderMap, name: &str) -> Option<String> {
    headers.get(name)?.to_str().ok().map(str::to_owned)
}

/// What an answer that is not the page is; a site that asks for rest gets it.
fn judge(site: &str, status: StatusCode, headers: &HeaderMap) -> Result<()> {
    let wait = head_of(headers, "retry-after").and_then(|text| text.trim().parse().ok()).unwrap_or(300).clamp(60, 3600);
    // (A 403 with nothing left is GitHub's way to say it.)
    let spent = status == StatusCode::FORBIDDEN && head_of(headers, "x-ratelimit-remaining").as_deref() == Some("0");
    if spent || status == StatusCode::TOO_MANY_REQUESTS {
        leave_alone(site, Duration::from_secs(wait));
        bail!(BUSY);
    }
    if head_of(headers, "cf-mitigated").is_some() {
        leave_alone(site, Duration::from_secs(wait));
        bail!(PERSON);
    }
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => bail!(PERSON),
        StatusCode::NOT_FOUND | StatusCode::GONE => bail!("[source-gone] The site has nothing at this address"),
        status if status.is_success() => Ok(()),
        status => bail!("The site answered {status}"),
    }
}

fn unanswered(error: reqwest::Error) -> anyhow::Error {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(&error);
    while let Some(why) = cause {
        if why.is::<OwnNetwork>() {
            return anyhow::anyhow!(OWN);
        }
        cause = why.source();
    }
    anyhow::Error::new(error.without_url()).context("[offline] Nobody answers")
}

fn read_all(response: Response, most: u64) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    response.take(most + 1).read_to_end(&mut body).context("[offline] The answer ended early")?;
    ensure!(body.len() as u64 <= most, "[source-big] The answer is larger than the launcher takes");
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_is_an_https_address_of_a_site() {
        let ok = |text: &str| typed(text).unwrap().to_string();
        assert_eq!(ok("mods.example.com/list"), "https://mods.example.com/list");
        assert_eq!(ok(" https://example.com/a.json#x "), "https://example.com/a.json");
        for bad in
            ["", "mods", "http://example.com/", "ftp://example.com/", "file:///C:/Windows", "javascript:alert(1)", "https://name:word@example.com/", "https://"]
        {
            assert!(typed(bad).unwrap_err().to_string().starts_with("[source-address]"), "{bad}");
        }
    }

    #[test]
    fn nothing_is_asked_in_the_players_network() {
        for host in [
            "127.0.0.1", "0x7f.1", "localhost", "localhost.", "a.localhost", "192.168.1.1", "10.0.0.1", "169.254.169.254", "100.64.0.1", "0.1.2.3",
            "255.255.255.255", "224.0.0.1", "[::1]", "[::ffff:127.0.0.1]", "[fd00::1]", "[fe80::1]", "[64:ff9b::7f00:1]", "[2002:c0a8:101::]",
        ] {
            let url = Url::parse(&format!("https://{host}/")).unwrap();
            assert_eq!(Net::new().unwrap().page(&url).unwrap_err().to_string(), OWN, "{host}");
        }
        for ip in ["1.0.0.1", "100.63.255.255", "172.32.0.1", "2606:4700::1111", "64:ff9b::8.8.8.8", "2002:808:808::1"] {
            assert!(!is_own(ip.parse().unwrap()), "{ip}");
        }
    }

    /// Past the check of the address, the client itself: `localhost` stands for any name that leads here.
    #[test]
    fn a_name_that_leads_into_the_players_network_is_not_connected_to() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://localhost:{}/", listener.local_addr().unwrap().port());
        let net = Net::new().unwrap();
        for client in [&net.client, &net.files] {
            assert_eq!(unanswered(client.get(&url).send().unwrap_err()).to_string(), OWN);
        }
    }

    #[test]
    fn a_site_that_asks_for_rest_gets_it() {
        let mut spent = HeaderMap::new();
        spent.insert("x-ratelimit-remaining", "0".parse().unwrap());
        assert_eq!(judge("https://spent.example", StatusCode::FORBIDDEN, &spent).unwrap_err().to_string(), BUSY);
        assert_eq!(take_turn("https://spent.example", PAUSE).unwrap_err().to_string(), BUSY);
        assert!(take_turn("https://other.example", PAUSE).is_ok());
        assert_eq!(judge("https://x.example", StatusCode::FORBIDDEN, &HeaderMap::new()).unwrap_err().to_string(), PERSON);
        assert!(judge("https://x.example", StatusCode::OK, &HeaderMap::new()).is_ok());
    }
}
