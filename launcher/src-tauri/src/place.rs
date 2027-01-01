//! What an address of the address book may be, and the list of the places the program starts from, which is not in the
//! repository. No dependency: `build.rs` reads it too, to check that list and to write it into the program.

const MAX_ADDRESS: usize = 300;

/// The sites that are GitHub, or serve what is on it. They count as one, and go as one.
const GITHUB: &str = "github.com";
const OF_GITHUB: &[&str] = &["githubusercontent.com", "github.io", "jsdelivr.net"];

/// A place of the program's list.
pub struct Place {
    /// The folder the book and the team's message are read from.
    pub folder: &'static str,
    /// The name each has there, when it is not the one every place had until 2.2.1: that one is found by a search.
    pub book: Option<&'static str>,
    pub message: Option<&'static str>,
    /// Who speaks there, when it is somebody who speaks at another place too. The first place of a voice is the one that
    /// writes to the others.
    pub voice: Option<&'static str>,
    /// The repository there whose releases are Mandy's.
    pub releases: Option<&'static str>,
}

/// What the program starts from: nothing at all when it was built without the list.
pub struct Program {
    pub places: &'static [Place],
    /// Mandy's other pages, that a message may open.
    pub links: &'static [&'static str],
    /// Where the games are counted and the bug reports go (`tools/live-count`); without it neither is done.
    pub relay: Option<&'static str>,
    /// The public halves of the keys that sign the address book (`seal.rs`), two at most: the one in use, and a spare kept
    /// apart. With one, nothing unsigned is listened to; without any, two voices that agree are.
    pub keys: &'static [&'static str],
}

/// A name with nothing an address gives a meaning to.
pub fn plain_name(name: &str) -> bool {
    !name.is_empty() && !name.contains("..") && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// The host of an address the book may have: https, a plain host name (no port, no user, no number for a name), then
/// plain names only.
pub fn host(address: &str) -> Option<&str> {
    let (host, path) = address.strip_prefix("https://")?.split_once('/')?;
    let label = |label: &str| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            // A name in another script is written this way: it can look like another one.
            && !label.starts_with("xn--")
            && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    let last = host.rsplit('.').next().unwrap_or_default();
    let names = path.strip_suffix('/').unwrap_or(path);
    let plain = address.len() <= MAX_ADDRESS
        && host.contains('.')
        && host.split('.').all(label)
        && last.bytes().all(|b| b.is_ascii_lowercase())
        && (names.is_empty() || names.split('/').all(|name| name != "." && plain_name(name)));
    plain.then_some(host)
}

/// The site of an address: the last two parts of its host, and GitHub for all that is GitHub's.
pub fn site(address: &str) -> Option<&str> {
    let host = host(address)?;
    let start = host.rmatch_indices('.').nth(1).map_or(0, |(at, _)| at + 1);
    let site = &host[start..];
    Some(if OF_GITHUB.contains(&site) { GITHUB } else { site })
}

/// Whether a repository is one of GitHub, whose addresses are not made as a forge's.
pub fn on_github(repository: &str) -> bool {
    host(repository) == Some(GITHUB)
}

/// What of `gone` says that something is no longer Mandy's: the name of a host (`forge.example`), which takes the whole site,
/// or the address of an account or a repository there (`https://forge.example/team`), which takes that alone.
#[allow(dead_code)]
pub fn can_be_gone(of: &str) -> bool {
    let name = host(&format!("https://{of}/")) == Some(of);
    name || host(of).is_some_and(|host| of.trim_end_matches('/').len() > "https://".len() + host.len())
}

/// Whether `address` is at `link`, an account or a repository, or under it. One of GitHub is the same under its other names, one
/// of a forge in its API.
fn is_under(address: &str, link: &str) -> bool {
    let (address, link) = (address.to_ascii_lowercase(), link.trim_end_matches('/').to_ascii_lowercase());
    let at = |start: &str| address.strip_prefix(start).is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '@']));
    let Some(path) = link.strip_prefix("https://github.com/") else {
        let of_api = link.strip_prefix("https://").and_then(|link| link.split_once('/')).map(|(host, path)| format!("https://{host}/api/v1/repos/{path}"));
        return at(&link) || of_api.is_some_and(|link| at(&link));
    };
    let (team, repository) = path.split_once('/').unwrap_or((path, ""));
    let same = ["https://github.com", "https://raw.githubusercontent.com", "https://api.github.com/repos", "https://cdn.jsdelivr.net/gh"];
    same.iter().any(|start| at(&format!("{start}/{path}"))) || at(format!("https://{team}.github.io/{repository}").trim_end_matches('/'))
}

/// Whether an address of Mandy is on one of the hosts of `gone`, which are no longer Mandy's: that host, or one under it; or at
/// one of its links ([`can_be_gone`]).
#[allow(dead_code)] // `build.rs` has no use for it.
pub fn is_gone(address: &str, gone: &[String]) -> bool {
    if gone.iter().any(|of| of.starts_with("https://") && is_under(address, of)) {
        return true;
    }
    let name = address.strip_prefix("https://").and_then(|rest| rest.split('/').next()).unwrap_or(address);
    let under = |of: &str| name == of || name.strip_suffix(of).is_some_and(|start| start.ends_with('.'));
    gone.iter().any(|of| under(of) || of == GITHUB && OF_GITHUB.iter().any(|copy| under(copy)))
}

/// A line of the list that is a place.
#[derive(Debug, PartialEq)]
pub struct Listed {
    pub folder: String,
    pub book: Option<String>,
    pub message: Option<String>,
    pub voice: Option<String>,
    pub releases: Option<String>,
}

/// The list, read.
#[derive(Debug, Default, PartialEq)]
pub struct List {
    pub places: Vec<Listed>,
    pub links: Vec<String>,
    pub relay: Option<String>,
    pub keys: Vec<String>,
}

const MAX_KEYS: usize = 2;

#[allow(dead_code)] // `build.rs` calls these, the launcher's tests check them.
impl List {
    /// Reads the list: one place a line, a folder over https that ends with `/`, then, if need be, `voice=<name>`,
    /// `releases=<repository>`, and `book=<file>` and `message=<file>`, the names the two files have there; or `link` and a
    /// page of Mandy; or, once, `relay` and its address; or `key` and a public key. An empty line and what follows a `#` are nothing. An error names the line and not what is in it: a build's output is read by others.
    pub fn read(text: &str) -> Result<Self, String> {
        let mut list = Self::default();
        for (at, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let wrong = |why: &str| Err(format!("line {}: {why}", at + 1));
            let mut words = line.split_whitespace().take_while(|word| !word.starts_with('#'));
            let Some(first) = words.next() else { continue };
            let folder = |address: &str| host(address).is_some() && address.ends_with('/');
            if first == "link" {
                match (words.next(), words.next()) {
                    (Some(page), None) if folder(page) => list.links.push(page.to_owned()),
                    _ => return wrong("a link is one address: https://, a host name, and a / at the end"),
                }
                continue;
            }
            if first == "relay" {
                match (words.next(), words.next()) {
                    (Some(address), None) if folder(address) && list.relay.is_none() => list.relay = Some(address.to_owned()),
                    _ => return wrong("there is one relay, and it is one address: https://, a host name, and a / at the end"),
                }
                continue;
            }
            if first == "key" {
                let plain = |key: &&str| key.len() == 64 && key.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'));
                match (words.next().filter(plain), words.next()) {
                    (Some(key), None) if list.keys.len() < MAX_KEYS && !list.keys.iter().any(|known| known == key) => list.keys.push(key.to_owned()),
                    _ => return wrong("a key is the public half of one: 64 digits from 0 to f, two keys at most"),
                }
                continue;
            }
            if !folder(first) {
                return wrong("it does not start with the address of a folder: https://, a host name, and a / at the end");
            }
            let mut place = Listed { folder: first.to_owned(), book: None, message: None, voice: None, releases: None };
            for word in words {
                match word.split_once('=') {
                    Some(("voice", name)) if place.voice.is_none() => {
                        let plain = (1..=32).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
                        if !plain {
                            return wrong("a voice is a name of small letters and numbers");
                        }
                        place.voice = Some(name.to_owned());
                    }
                    Some(("releases", repository)) if place.releases.is_none() => {
                        // https://<host>/<team>/<repository>
                        if host(repository).is_none() || repository.ends_with('/') || repository.split('/').count() != 5 {
                            return wrong("its releases are not at a repository: https://host/team/repository");
                        }
                        place.releases = Some(repository.to_owned());
                    }
                    Some((which @ ("book" | "message"), name)) => {
                        let file = if which == "book" { &mut place.book } else { &mut place.message };
                        if file.is_some() || !plain_name(name) || name.starts_with('.') {
                            return wrong("book= and message= are the name of a file, once each");
                        }
                        if name.to_ascii_lowercase().contains("mandy") {
                            return wrong("the name of a file has the word that is searched for");
                        }
                        *file = Some(name.to_owned());
                    }
                    _ => return wrong("after the folder there is only voice=, releases=, book= and message=, once each"),
                }
            }
            if place.book.is_some() && place.book == place.message {
                return wrong("the book and the message have the same name");
            }
            for other in &list.places {
                let one_voice = place.voice.is_some() && place.voice == other.voice;
                if site(&place.folder) == site(&other.folder) && !one_voice {
                    return wrong("it is on the same site as another line: they are one voice, give both the same voice=");
                }
                // (What one place writes to another has the same names there.)
                let has = |of: &Listed, name: &String| [&of.book, &of.message].into_iter().flatten().any(|other| other == name);
                if !one_voice && [&place.book, &place.message].into_iter().flatten().any(|name| has(other, name)) {
                    return wrong("a file has the same name as at another place: one that is found gives the other away");
                }
                if let (Some(here), Some(there)) = (&place.releases, &other.releases)
                    && on_github(here) == on_github(there)
                {
                    return wrong("a second place of releases of the same kind: there is one forge, and one GitHub");
                }
            }
            list.places.push(place);
        }
        Ok(list)
    }

    /// How many voices its places have.
    pub fn voices(&self) -> usize {
        let mut voices: Vec<&str> =
            self.places.iter().filter_map(|place| place.voice.as_deref().or_else(|| site(&place.folder))).collect();
        voices.sort_unstable();
        voices.dedup();
        voices.len()
    }

    /// The list as `address_book.rs` includes it.
    pub fn code(&self) -> String {
        let places = self.places.iter().map(|place| {
            format!(
                "crate::place::Place {{ folder: {:?}, book: {:?}, message: {:?}, voice: {:?}, releases: {:?} }}",
                place.folder, place.book, place.message, place.voice, place.releases
            )
        });
        let places = places.collect::<Vec<_>>().join(", ");
        format!("crate::place::Program {{ places: &[{places}], links: &{:?}, relay: {:?}, keys: &{:?} }}", self.links, self.relay, self.keys)
    }
}
