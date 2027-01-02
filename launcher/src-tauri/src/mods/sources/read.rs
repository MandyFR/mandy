//! What a source says of its mods: an open catalogue (one JSON file, docs/mod-sources.md), the releases of a GitHub repository, or an RSS or Atom feed.
//!
//! Adapted from a GPL-3.0-or-later launcher (docs/credits.md).

use anyhow::{Context, Result, ensure};
use quick_xml::{Reader, events::Event};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MOST_MODS: usize = 5_000;
const NOTHING: &str = "[source-nothing] There is no list of mods at this address that the launcher reads";

/// A mod a source offers.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Offer {
    /// Tells it apart in its source.
    pub id: String,
    pub title: String,
    pub author: String,
    pub version: String,
    /// `2026-12-20`; empty when it is not said.
    pub date: String,
    pub summary: String,
    /// The mod's own page.
    pub page: Option<String>,
    /// What the launcher can download; without it there is only the page.
    pub file: Option<Asset>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Asset {
    pub name: String,
    #[serde(skip)]
    pub url: Url,
    pub size: Option<u64>,
    /// Where the source tells it: the file has to have it.
    pub sha256: Option<String>,
}

#[derive(Debug, Default)]
pub struct Listing {
    pub name: String,
    pub offers: Vec<Offer>,
    /// The next part of a long catalogue.
    pub next: Option<Url>,
}

/// Text as one line, without tags, of at most `most` letters.
fn plain(text: &str, most: usize) -> String {
    let (mut out, mut tag) = (String::new(), false);
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '<' if !tag && letters.peek().is_some_and(|next| next.is_ascii_alphabetic() || "/!?".contains(*next)) => tag = true,
            '>' if tag => {
                tag = false;
                out.push(' ');
            }
            _ if tag => {}
            // Nothing that turns the writing around, or cannot be seen.
            letter if letter.is_control() || matches!(letter, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') => out.push(' '),
            letter => out.push(letter),
        }
    }
    for (name, letter) in [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")] {
        out = out.replace(name, letter);
    }
    let line = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= most { line } else { line.chars().take(most - 1).chain(['…']).collect() }
}

fn day(text: &str) -> String {
    let day = text.trim().get(..10).unwrap_or_default();
    let good = day.len() == 10 && day.char_indices().all(|(at, letter)| if at == 4 || at == 7 { letter == '-' } else { letter.is_ascii_digit() });
    if good { day.to_owned() } else { String::new() }
}

fn hash(text: &str) -> Option<String> {
    let hash = text.trim().trim_start_matches("sha256:").to_ascii_lowercase();
    (hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(hash)
}

/// The name of a file the launcher can import; None for any other.
fn mod_file(name: &str) -> Option<String> {
    let kind = name.rsplit_once('.')?.1.to_ascii_lowercase();
    (["zip", "dll", "asi", "luau"].contains(&kind.as_str()) && name.len() <= 150 && crate::mods::switch::safe_name(name)).then(|| name.to_owned())
}

fn asset(url: Url, name: Option<&str>) -> Option<Asset> {
    let last = url.path_segments()?.next_back()?.replace("%20", " ");
    Some(Asset { name: mod_file(name.unwrap_or(&last))?, url, size: None, sha256: None })
}

fn web(base: &Url, text: &str) -> Option<Url> {
    base.join(text.trim()).ok().filter(|url| matches!(url.scheme(), "https") || url.origin() == base.origin())
}

/// The address of a repository's interface, for a page of it on github.com.
pub fn repository(url: &Url) -> Option<Url> {
    if !matches!(url.host_str()?, "github.com" | "www.github.com") {
        return None;
    }
    let mut parts = url.path_segments()?.filter(|part| !part.is_empty());
    let (owner, name) = (parts.next()?, parts.next()?);
    let name = name.strip_suffix(".git").unwrap_or(name);
    let good = |part: &str| !part.is_empty() && !part.starts_with('.') && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    (good(owner) && good(name)).then(|| Url::parse(&format!("{}repos/{owner}/{name}/releases?per_page=30", super::net::GITHUB_API)).ok()).flatten()
}

/// The newest release with a file to import, a finished one before a trial: the repository is one mod.
pub fn releases(source: &Url, body: &str) -> Result<Listing> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        name: Option<String>,
        #[serde(default)]
        draft: bool,
        #[serde(default)]
        prerelease: bool,
        published_at: Option<String>,
        #[serde(default)]
        assets: Vec<File>,
    }
    #[derive(Deserialize)]
    struct File {
        /// Its address in the interface, which gives the file itself.
        url: String,
        name: String,
        size: u64,
        digest: Option<String>,
    }
    let releases: Vec<Release> = serde_json::from_str(body).ok().context(NOTHING)?;
    let mut parts = source.path_segments().context(NOTHING)?.filter(|part| !part.is_empty());
    let (author, title) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let title = title.strip_suffix(".git").unwrap_or(title);
    let page = format!("https://github.com/{author}/{title}");
    let with_files = || releases.iter().filter(|one| !one.draft && one.assets.iter().any(|file| mod_file(&file.name).is_some()));
    let release = with_files().find(|one| !one.prerelease).or_else(|| with_files().next());
    let offers = release.into_iter().flat_map(|release| release.assets.iter().map(move |file| (release, file))).filter_map(|(release, file)| {
        let url = Url::parse(&file.url).ok().filter(|url| url.as_str().starts_with(super::net::GITHUB_API))?;
        Some(Offer {
            id: file.name.clone(),
            title: title.to_owned(),
            author: author.to_owned(),
            version: plain(&release.tag_name, 40),
            date: release.published_at.as_deref().map(day).unwrap_or_default(),
            summary: plain(&format!("{} {}", release.name.as_deref().unwrap_or_default(), file.name), 240),
            page: Some(page.clone()),
            file: Some(Asset { name: mod_file(&file.name)?, url, size: Some(file.size), sha256: file.digest.as_deref().and_then(hash) }),
        })
    });
    Ok(Listing { name: format!("{author}/{title}"), offers: offers.collect(), next: None })
}

/// A catalogue or a feed, whichever `body` is; `at` is where it was found.
pub fn list(at: &Url, body: &str) -> Result<Listing> {
    let body = body.trim_start_matches('\u{feff}').trim_start();
    if body.starts_with('<') { feed(at, body) } else { catalogue(at, body) }
}

fn catalogue(at: &Url, body: &str) -> Result<Listing> {
    let json: Value = serde_json::from_str(body).ok().context(NOTHING)?;
    let mods = json.as_array().or_else(|| json.get("mods")?.as_array()).context(NOTHING)?;
    let text = |value: &Value, key: &str| match value.get(key) {
        Some(Value::String(text)) => Some(text.trim().to_owned()).filter(|text| !text.is_empty()),
        Some(Value::Number(number)) => Some(number.to_string()),
        _ => None,
    };
    let file = |value: &Value| {
        let mut file = asset(web(at, &text(value, "download_url")?)?, text(value, "file_name").as_deref())?;
        file.sha256 = text(value, "sha256").as_deref().and_then(hash);
        file.size = value.get("size").and_then(Value::as_u64).filter(|size| *size > 0);
        // A hash that is none is not passed over: the file would go unchecked where its source wanted it checked.
        (file.sha256.is_some() || text(value, "sha256").is_none()).then_some(file)
    };
    let offers: Vec<Offer> = mods
        .iter()
        .take(MOST_MODS)
        .filter_map(|value| {
            let newest = value.get("versions").and_then(Value::as_array).and_then(|versions| versions.first());
            let own = |key: &str| text(value, key).or_else(|| text(newest?, key)).unwrap_or_default();
            Some(Offer {
                id: text(value, "id")?,
                title: plain(&text(value, "title")?, 120),
                author: plain(&own("author"), 80),
                version: plain(&own("version"), 40),
                date: day(&own("updated_at")),
                summary: plain(&text(value, "summary").or_else(|| text(value, "description")).unwrap_or_default(), 240),
                page: text(value, "homepage").and_then(|page| web(at, &page)).map(String::from),
                file: file(value).or_else(|| file(newest?)),
            })
        })
        .collect();
    ensure!(!offers.is_empty() || mods.is_empty(), NOTHING);
    let next = text(&json, "next").and_then(|next| web(at, &next));
    Ok(Listing { name: plain(&text(&json, "name").unwrap_or_default(), 80), offers, next })
}

/// `Sun, 20 Dec 2026 10:00:00 GMT` as `2026-12-20`.
fn rss_day(text: &str) -> String {
    const MONTHS: &str = "JanFebMarAprMayJunJulAugSepOctNovDec";
    let words: Vec<&str> = text.split_once(',').map_or(text, |(_, rest)| rest).split_whitespace().collect();
    let [number, month, year, ..] = words[..] else { return String::new() };
    let Some(month) = month.get(..3).and_then(|month| MONTHS.find(month)).filter(|at| at % 3 == 0) else { return String::new() };
    day(&format!("{year}-{:02}-{number:0>2}", month / 3 + 1))
}

fn feed(at: &Url, body: &str) -> Result<Listing> {
    let mut reader = Reader::from_str(body);
    let (mut open, mut text): (Vec<String>, String) = (Vec::new(), String::new());
    let mut listing = Listing::default();
    let mut entry: Option<Offer> = None;
    let mut known = false;
    loop {
        let event = reader.read_event().ok().context(NOTHING)?;
        match &event {
            Event::Start(tag) | Event::Empty(tag) => {
                let name = tag.local_name().as_ref().to_owned();
                known |= matches!(name.as_str(), "rss" | "feed" | "RDF");
                ensure!(known, NOTHING);
                text.clear();
                let attribute = |wanted: &str| {
                    let found = tag.attributes().flatten().find(|one| one.key.as_ref() == wanted)?;
                    Some(found.unescape_value().ok()?.into_owned())
                };
                match name.as_str() {
                    "item" | "entry" => entry = Some(Offer::default()),
                    "enclosure" | "link" => {
                        let hangs = name == "enclosure" || attribute("rel").as_deref() == Some("enclosure");
                        let is_page = attribute("rel").is_none_or(|rel| rel == "alternate");
                        let url = attribute(if name == "enclosure" { "url" } else { "href" }).and_then(|url| web(at, &url));
                        if let (Some(entry), Some(url)) = (&mut entry, url) {
                            if hangs {
                                let size = attribute("length").and_then(|size| size.parse().ok()).filter(|size| *size > 0);
                                entry.file = entry.file.take().or_else(|| Some(Asset { size, ..asset(url, None)? }));
                            } else if is_page {
                                entry.page = Some(url.into());
                            }
                        }
                    }
                    _ => {}
                }
                if matches!(event, Event::Start(_)) {
                    open.push(name);
                }
            }
            Event::Text(part) => text.push_str(part),
            Event::CData(part) => text.push_str(part),
            Event::GeneralRef(part) => match part.resolve_char_ref().ok().flatten() {
                Some(letter) => text.push(letter),
                None => text.push_str(quick_xml::escape::resolve_xml_entity(part).unwrap_or(" ")),
            },
            Event::End(_) => {
                let name = open.pop().unwrap_or_default();
                let inside = open.last().map(String::as_str).unwrap_or_default();
                match (&mut entry, name.as_str(), inside) {
                    (Some(_), "item" | "entry", _) => {
                        let mut done = entry.take().unwrap_or_default();
                        if done.id.is_empty() {
                            done.id = done.page.clone().unwrap_or_else(|| done.title.clone());
                        }
                        if !done.title.is_empty() && (done.file.is_some() || done.page.is_some()) && listing.offers.len() < MOST_MODS {
                            listing.offers.push(done);
                        }
                    }
                    (Some(entry), "title", "item" | "entry") => entry.title = plain(&text, 120),
                    (Some(entry), "link", "item") => entry.page = web(at, &text).map(String::from),
                    (Some(entry), "guid" | "id", "item" | "entry") => entry.id = plain(&text, 300),
                    (Some(entry), "creator" | "author", "item") | (Some(entry), "name", "author") => entry.author = plain(&text, 80),
                    (Some(entry), "pubDate", _) => entry.date = rss_day(&text),
                    (Some(entry), "updated" | "published" | "date", _) => entry.date = day(&text),
                    (Some(entry), "description" | "summary", _) => entry.summary = plain(&text, 240),
                    (None, "title", "channel" | "feed") => listing.name = plain(&text, 80),
                    _ => {}
                }
                text.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    ensure!(!listing.offers.is_empty(), NOTHING);
    Ok(listing)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    fn at() -> Url {
        Url::parse("https://example.com/mods/list.json").unwrap()
    }

    /// The example shown to those who write a catalogue.
    #[test]
    fn the_documented_example_is_read() {
        let text = include_str!("../../../../../docs/mod-sources.md");
        let example = text.split("```json").nth(1).unwrap().split("```").next().unwrap();
        let listing = list(&at(), example).unwrap();
        assert_eq!((listing.name.as_str(), listing.offers.len()), ("Example catalogue", 2));
        let first = &listing.offers[0];
        assert_eq!((first.title.as_str(), first.version.as_str(), first.date.as_str()), ("Beach camp", "1.1.0", "2026-12-20"));
        let file = first.file.as_ref().unwrap();
        assert_eq!(file.url.as_str(), "https://example.com/mods/files/beach-camp-1.1.0.zip");
        assert_eq!((file.name.as_str(), file.sha256.as_deref(), file.size), ("beach-camp-1.1.0.zip", Some(HASH), Some(18685)));
        let second = &listing.offers[1];
        assert!(second.file.is_none() && second.page.as_deref() == Some("https://example.com/night-drive"));
    }

    #[test]
    fn a_bad_mod_does_not_spoil_the_others() {
        let body = format!(
            r#"{{"next":"2.json","mods":[{{"id":1,"title":"<b>Good</b>  one","download_url":"javascript:alert(1)"}},{{"title":"No id"}},7,null,
            {{"id":"http","title":"x","download_url":"http://example.com/a.zip"}},{{"id":"exe","title":"x","download_url":"/a.exe"}},
            {{"id":"hash","title":"x","download_url":"/a.zip","sha256":"xyz"}},{{"id":"name","title":"x","download_url":"/a.zip","file_name":"..\\a.zip"}},
            {{"id":"newest","title":"x","versions":[{{"version":"2","download_url":"/b.zip","sha256":"{HASH}"}},{{"version":"1","download_url":"/a.zip"}}]}}]}}"#
        );
        let listing = list(&at(), &body).unwrap();
        assert_eq!(listing.next.unwrap().as_str(), "https://example.com/mods/2.json");
        assert_eq!(listing.offers[0].title, "Good one");
        let (last, others) = listing.offers.split_last().unwrap();
        assert_eq!(others.len(), 5);
        assert!(others.iter().all(|offer| offer.file.is_none()), "{others:?}");
        assert_eq!((last.version.as_str(), last.file.as_ref().unwrap().name.as_str()), ("2", "b.zip"));
        for body in ["{}", "{", r#"{"mods":7}"#, r#"[{"a":1}]"#, "7", "<html><body>x</body></html>", "<rss", "<rss><channel><title>x</title></channel></rss>"] {
            assert!(list(&at(), body).unwrap_err().to_string().starts_with("[source-nothing]"), "{body}");
        }
        assert!(list(&at(), r#"{"mods":[]}"#).unwrap().offers.is_empty());
    }

    #[test]
    fn a_feeds_entries_are_mods() {
        let rss = r#"<?xml version="1.0"?><rss version="2.0" xmlns:dc="http://purl.org/dc/elements/1.1/"><channel><title>Mods &amp; more</title>
            <link>https://example.com</link><item><title>Beach camp 1.1</title><link>https://example.com/camp</link><dc:creator>Someone</dc:creator>
            <pubDate>Sun, 6 Dec 2026 10:00:00 GMT</pubDate><description><![CDATA[<p>A tent &amp; a fire.</p>]]></description>
            <enclosure url="https://example.com/camp-1.1.zip" length="100" type="application/zip"/></item>
            <item><title>News</title><link>https://example.com/news</link></item></channel></rss>"#;
        let listing = list(&at(), rss).unwrap();
        assert_eq!(listing.name, "Mods & more");
        let first = &listing.offers[0];
        assert_eq!((first.author.as_str(), first.date.as_str(), first.summary.as_str()), ("Someone", "2026-12-06", "A tent & a fire."));
        assert_eq!((first.page.as_deref(), first.file.as_ref().unwrap().name.as_str()), (Some("https://example.com/camp"), "camp-1.1.zip"));
        assert!(listing.offers[1].file.is_none());

        let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Mods</title><entry><title>Camp</title><id>1</id><updated>2026-12-20T10:00:00Z</updated>
            <author><name>Someone</name></author><link href="/camp"/><link rel="enclosure" href="/camp.zip"/><summary>A tent.</summary></entry></feed>"#;
        let listing = list(&at(), atom).unwrap();
        let first = &listing.offers[0];
        assert_eq!((first.id.as_str(), first.author.as_str(), first.date.as_str()), ("1", "Someone", "2026-12-20"));
        assert_eq!((first.page.as_deref(), first.file.as_ref().unwrap().url.as_str()), (Some("https://example.com/camp"), "https://example.com/camp.zip"));
    }

    #[test]
    fn a_repository_is_its_newest_finished_release() {
        let url = Url::parse("https://github.com/someone/tool.git").unwrap();
        assert_eq!(repository(&url).unwrap().as_str(), "https://api.github.com/repos/someone/tool/releases?per_page=30");
        for other in ["https://github.com/someone", "https://github.com/../x", "https://example.com/a/b"] {
            assert!(repository(&Url::parse(other).unwrap()).is_none(), "{other}");
        }
        let file = |name: &str, host: &str| format!(r#"{{"url":"https://{host}/repos/someone/tool/releases/assets/1","name":"{name}","size":5,"digest":"sha256:{HASH}"}}"#);
        let body = format!(
            r#"[{{"tag_name":"v3","prerelease":true,"assets":[{}]}},{{"tag_name":"v2","name":"Two","published_at":"2026-12-20T10:00:00Z","assets":[{},{},{}]}}]"#,
            file("t.zip", "api.github.com"), file("tool.zip", "api.github.com"), file("setup.exe", "api.github.com"), file("b.zip", "evil.example")
        );
        let listing = releases(&url, &body).unwrap();
        assert_eq!(listing.offers.len(), 1);
        let offer = &listing.offers[0];
        assert_eq!((offer.title.as_str(), offer.version.as_str(), offer.summary.as_str()), ("tool", "v2", "Two tool.zip"));
        assert_eq!(offer.file.as_ref().unwrap().sha256.as_deref(), Some(HASH));
    }
}
