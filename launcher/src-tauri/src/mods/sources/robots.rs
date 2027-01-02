//! robots.txt, as RFC 9309 has it: what a site lets programs read.
//!
//! Adapted from a GPL-3.0-or-later launcher (docs/credits.md).

use std::time::Duration;

use reqwest::Url;

/// The name a site's rules can call this launcher by, in small letters. Without rules for it, those for all programs (`*`) count.
const NAME: &str = "mandy-launcher";

#[derive(Debug, Default, PartialEq)]
pub struct Robots {
    rules: Vec<(bool, String)>,
    pub pause: Option<Duration>,
}

#[derive(Default)]
struct Group {
    names: Vec<String>,
    rules: Robots,
}

impl Robots {
    pub fn parse(text: &str) -> Self {
        let mut groups: Vec<Group> = Vec::new();
        // Names that follow each other share the rules after them.
        let mut naming = false;
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.split('#').next().unwrap_or_default();
            let Some((key, value)) = line.split_once(':') else { continue };
            let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
            if key == "user-agent" {
                if !naming {
                    groups.push(Group::default());
                }
                naming = true;
                if let Some(group) = groups.last_mut() {
                    group.names.push(value.to_ascii_lowercase());
                }
                continue;
            }
            let Some(group) = groups.last_mut() else { continue };
            match key.as_str() {
                "allow" | "disallow" => {
                    naming = false;
                    // (An empty Disallow forbids nothing.)
                    if !value.is_empty() {
                        group.rules.rules.push((key == "allow", value.to_owned()));
                    }
                }
                "crawl-delay" => {
                    naming = false;
                    let seconds = value.parse().ok().filter(|time| (0.0..=3600.0).contains(time));
                    group.rules.pause = seconds.map(Duration::from_secs_f64);
                }
                _ => {}
            }
        }
        let wanted = if groups.iter().any(|group| group.names.iter().any(|name| name == NAME)) { NAME } else { "*" };
        let mut robots = Robots::default();
        for group in groups.into_iter().filter(|group| group.names.iter().any(|name| name == wanted)) {
            robots.rules.extend(group.rules.rules);
            robots.pause = robots.pause.max(group.rules.pause);
        }
        robots
    }

    /// The longest rule that fits counts, and of two as long the one that allows.
    pub fn allows(&self, url: &Url) -> bool {
        let path = url.query().map_or_else(|| url.path().to_owned(), |query| format!("{}?{query}", url.path()));
        let fitting = self.rules.iter().filter(|(_, rule)| fits(rule, &path));
        fitting.max_by_key(|(allow, rule)| (rule.len(), *allow)).is_none_or(|(allow, _)| *allow)
    }
}

/// `*` is any text, and `$` at the end is the end; else the start has to fit.
fn fits(rule: &str, path: &str) -> bool {
    let (rule, whole) = rule.strip_suffix('$').map_or((rule, false), |rule| (rule, true));
    let mut parts = rule.split('*');
    let Some(mut rest) = path.strip_prefix(parts.next().unwrap_or_default()) else { return false };
    let parts: Vec<&str> = parts.collect();
    for (at, part) in parts.iter().enumerate() {
        if whole && at + 1 == parts.len() {
            return rest.ends_with(part);
        }
        let Some(found) = rest.find(part) else { return false };
        rest = &rest[found + part.len()..];
    }
    !whole || rest.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allows(robots: &str, path: &str) -> bool {
        Robots::parse(robots).allows(&Url::parse(&format!("https://example.com{path}")).unwrap())
    }

    #[test]
    fn the_rules_for_all_programs_count_unless_some_are_for_this_one() {
        let text = "User-agent: Other\nDisallow: /\n\nUser-agent: *\nDisallow: /private/ # no\nAllow: /private/mods\nDisallow: /*.php$\nCrawl-delay: 2\n";
        for (path, allowed) in
            [("/", true), ("/private/a", false), ("/private/mods/1", true), ("/a/b.php", false), ("/a/b.php?x=1", true)]
        {
            assert_eq!(allows(text, path), allowed, "{path}");
        }
        assert_eq!(Robots::parse(text).pause, Some(Duration::from_secs(2)));
        let own = "User-agent: *\nAllow: /\n\nUser-agent: SomeBot\nUser-agent: Mandy-Launcher\nDisallow: /\n";
        assert!(!allows(own, "/mods/"));
    }

    #[test]
    fn no_rules_allow_everything() {
        for text in ["", "<html>not found</html>", "User-agent: *\nDisallow:\n", "User-agent: *\nDisallow: /a\nAllow: /a\n"] {
            assert!(allows(text, "/a"), "{text}");
        }
        assert!(!allows("\u{feff}User-Agent: *\r\nDisallow: /\r\n", "/a"));
        assert!(!allows("User-agent: *\nDisallow: /*/download/\n", "/en/download/1"));
    }
}
