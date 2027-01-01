//! Takes out of a text, before it leaves the PC in a bug report (`report.rs`), what says who the player is and what
//! belongs to the game: the Windows user, the folders, the PC's name, network addresses, invites and names of an online
//! session, anything that looks like a token; and the lines that show the game's shaders or memory.
//!
//! It takes too much rather than too little: a word lost from a log costs a question, a name that stays cannot be taken
//! back. Each rule has its test below; a new line of the game that names somebody needs one here.

use std::{
    ops::Range,
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};

use regex::{Captures, Regex};

use crate::{address_book, config::Config};

/// What this PC and this player are called, to be taken out wherever it stands.
pub struct Private {
    /// Mandy's folders, then the player's and all those above: what each is called instead.
    folders: Vec<(Regex, &'static str)>,
    names: Vec<(Regex, &'static str)>,
}

/// The names of an account, a PC and a player.
#[derive(Default)]
struct Names {
    user: Vec<String>,
    pc: Vec<String>,
    online: Vec<String>,
    /// The hosts of `address_book.rs` that are not in the repository.
    places: Vec<String>,
}

/// A folder of the player.
const FOLDER: &str = "<folder>";

/// A pattern for `name` as a log may have it: an accent that Windows wrote in another code page comes as one to three
/// replacement characters (`J\u{fffd}r\u{fffd}me`).
fn spelled(name: &str) -> String {
    name.chars()
        .map(|c| {
            let same = regex::escape(c.encode_utf8(&mut [0; 4]));
            if c.is_ascii() { same } else { format!("(?:{same}|\u{fffd}{{1,3}})") }
        })
        .collect()
}

/// The drive and the names of a full path, ready for a pattern; `None` for a drive alone and for no path.
fn parts(folder: &Path) -> Option<Vec<String>> {
    let parts: Vec<String> = folder
        .components()
        .filter_map(|part| match part {
            Component::Prefix(prefix) => Some(spelled(&prefix.as_os_str().to_string_lossy())),
            Component::Normal(name) => Some(spelled(&name.to_string_lossy())),
            _ => None,
        })
        .collect();
    (parts.len() > 1).then_some(parts)
}

/// Names that say nothing of anybody, and words a log needs.
const COMMON: &[&str] = &[
    "admin", "administrateur", "administrator", "all users", "amd", "default", "desktop", "game", "gamer", "gaming",
    "geforce", "home", "intel", "laptop", "leonida", "mandy", "nvidia", "owner", "player", "public", "radeon", "user",
    "utilisateur", "windows", "workgroup",
];

/// The same on Linux: the names a PC or its account has when nobody chose one, and words of every log.
#[cfg(target_os = "linux")]
const COMMON_ON_LINUX: &[&str] = &[
    "archlinux", "deck", "linux", "live", "localhost", "localhost.localdomain", "pop-os", "proton", "steam",
    "steamdeck", "wine",
];

/// The names of the distribution in the text of `/etc/os-release` (`fedora`, `bazzite`, and what they are made from).
/// Many installers call the PC by it: hidden, a report would not say what it runs on.
#[cfg(target_os = "linux")]
fn distribution_names(os_release: &str) -> Vec<String> {
    os_release
        .lines()
        .filter_map(|line| line.trim().split_once('='))
        .filter(|(key, _)| matches!(*key, "ID" | "ID_LIKE" | "VARIANT_ID" | "NAME" | "DEFAULT_HOSTNAME"))
        .flat_map(|(_, value)| value.trim_matches(['"', '\'']).split_whitespace().map(str::to_lowercase).collect::<Vec<_>>())
        .collect()
}

/// Whether `name`, of this PC or its account, says nothing of anybody on Linux.
#[cfg(target_os = "linux")]
fn is_everybodys(name: &str, os_release: &str) -> bool {
    let name = name.trim().to_lowercase();
    COMMON_ON_LINUX.contains(&name.as_str()) || distribution_names(os_release).contains(&name)
}

fn compiled(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a pattern of this file")
}

impl Private {
    /// The names and folders of this PC, and the player's name online (`online.ini`, beside `settings.ini`).
    pub fn of(config: &Config, base: &Path) -> Self {
        let var = |key: &str| std::env::var(key).ok();
        let home = var("USERPROFILE").or_else(|| var("HOME")).map(PathBuf::from);
        let paths = &config.paths;
        let mandy = [
            (paths.data_dir.clone(), "<data>"),
            (paths.cache_dir.clone(), "<cache>"),
            (paths.game_dir.clone(), "<game>"),
            (paths.shader_replace.clone(), "<shaders>"),
            (paths.leonida_exe.parent().map(Path::to_owned).unwrap_or_default(), "<mandy>"),
            (base.to_owned(), "<launcher>"),
        ];
        let own: Vec<PathBuf> = home.iter().cloned().chain([std::env::temp_dir()]).collect();
        let online = crate::settings::path(&paths.data_dir).with_file_name("online.ini");
        #[cfg(target_os = "linux")]
        let somebodys = {
            let os_release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
            move |name: &String| !is_everybodys(name, &os_release)
        };
        #[cfg(not(target_os = "linux"))]
        let somebodys = |_: &String| true;
        Self::new(
            &mandy,
            &own,
            Names {
                user: ["USERNAME", "USER"]
                    .into_iter()
                    .filter_map(var)
                    .chain(home.and_then(|home| Some(home.file_name()?.to_string_lossy().into_owned())))
                    .filter(&somebodys)
                    .collect(),
                pc: ["COMPUTERNAME", "USERDOMAIN"]
                    .into_iter()
                    .filter_map(var)
                    // Linux keeps the PC's name there.
                    .chain(std::fs::read_to_string("/proc/sys/kernel/hostname").ok().map(|name| name.trim().to_owned()))
                    .filter(&somebodys)
                    .collect(),
                online: std::fs::read_to_string(online).ok().as_deref().and_then(online_name).into_iter().collect(),
                places: address_book::hidden_hosts().map(str::to_owned).collect(),
            },
        )
    }

    /// `mandy`: folders whose files a log may name; `own`: the player's. Those above either are the player's too.
    fn new(mandy: &[(PathBuf, &'static str)], own: &[PathBuf], names: Names) -> Self {
        let mut ours: Vec<(Vec<String>, &'static str)> = Vec::new();
        let mut above: Vec<(Vec<String>, &'static str)> = Vec::new();
        for (folder, name) in mandy {
            ours.extend(parts(folder).map(|parts| (parts, *name)));
        }
        for folder in own.iter().flat_map(|folder| folder.ancestors()).chain(mandy.iter().flat_map(|(f, _)| f.ancestors().skip(1))) {
            above.extend(parts(folder).map(|parts| (parts, FOLDER)));
        }
        // The longest first: a folder before the one it is in.
        ours.sort_by_key(|(parts, _)| std::cmp::Reverse(parts.len()));
        above.sort_by_key(|(parts, _)| std::cmp::Reverse(parts.len()));
        above.dedup();
        // Linux: a full path starts with a bar, and the game sees it on Wine's drive Z.
        let start = if cfg!(windows) { "" } else { r"(?:\bz:)?[\\/]+" };
        // The game and Windows write the same folder with either bar, or two of them.
        let folders = ours
            .iter()
            .chain(&above)
            .map(|(parts, name)| (compiled(&format!(r"(?i){start}{}", parts.join(r"[\\/]+"))), *name))
            .collect();
        let word = |name: &String, any_case: bool| {
            let name = name.trim();
            (name.chars().count() >= 3 && !COMMON.contains(&name.to_lowercase().as_str()))
                .then(|| compiled(&format!("{}{}", if any_case { "(?i)" } else { "" }, spelled(name))))
        };
        let user = names.user.iter().filter_map(|name| Some((word(name, true)?, "<user>")));
        let pc = names.pc.iter().filter_map(|name| Some((word(name, true)?, "<pc>")));
        let online = names.online.iter().filter_map(|name| Some((word(name, false)?, "<player>")));
        // Where the launcher also looks for news of Mandy: not said in the repository, so not here either.
        let places = names.places.iter().map(|host| (compiled(&format!("(?i){}", regex::escape(host))), "<place>"));
        Self { folders, names: user.chain(pc).chain(online).chain(places).collect() }
    }

    /// `text` as it may leave the PC.
    pub fn scrub(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut left_out = false;
        for line in text.lines() {
            if game_content(line) {
                // Said once for a run of them.
                if !std::mem::replace(&mut left_out, true) {
                    out.push_str("[game data left out]\n");
                }
                continue;
            }
            left_out = false;
            out.push_str(&self.line(line));
            out.push('\n');
        }
        if !text.ends_with('\n') {
            out.pop();
        }
        out
    }

    fn line(&self, line: &str) -> String {
        let mut line = players(line);
        // Windows writes the same paths with a device prefix or in the device namespace; take that off first, so the
        // folders known below and the path rules that follow see an ordinary path.
        line = unwrap_device_paths(&line);
        for (folder, name) in &self.folders {
            line = replace_where(&line, folder, |text, at| {
                // `C:\Games` is not `C:\Games2`.
                (!text[at.end..].starts_with(char::is_alphanumeric)).then_some(*name)
            });
        }
        line = paths(&line);
        line = secrets(&line);
        line = addresses(&line);
        line = invites(&line);
        for (name, instead) in &self.names {
            line = replace_where(&line, name, |text, at| whole_word(text, &at).then_some(*instead));
        }
        line
    }
}

/// The `name` of the F1 menu's `online.ini` (`leonida_hle::settings::online`).
fn online_name(ini: &str) -> Option<String> {
    ini.lines()
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim() == "name")
        .map(|(_, name)| name.trim().to_owned())
}

/// `text` with each match of `pattern` that `instead` has something for replaced by it. One it has nothing for may
/// hide another that starts inside it: the search goes on from its second character.
fn replace_where<'a>(text: &str, pattern: &Regex, instead: impl Fn(&str, Range<usize>) -> Option<&'a str>) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut copied, mut from) = (0, 0);
    while let Some(found) = pattern.find_at(text, from) {
        if let Some(instead) = instead(text, found.range()) {
            out.push_str(&text[copied..found.start()]);
            out.push_str(instead);
            copied = found.end();
            from = found.end();
        } else {
            from = found.start() + found.as_str().chars().next().map_or(1, char::len_utf8);
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// No letter or digit goes on from `at` on either side.
fn whole_word(text: &str, at: &Range<usize>) -> bool {
    !text[..at.start].ends_with(char::is_alphanumeric) && !text[at.end..].starts_with(char::is_alphanumeric)
}

// ---------------------------------------------------------------------------
// Online: who plays with whom
// ---------------------------------------------------------------------------

/// The lines of the online game that name players, or repeat what somebody wrote: the sentence stays, not the name.
fn players(line: &str) -> String {
    // What the game answers to its own online commands, and one given to it in the advanced options.
    static SAID: LazyLock<Regex> =
        LazyLock::new(|| compiled(r"(?i)(game actions: online [\w -]+:|\bonline[ _](?:join|chat|say|name)\b).*"));
    static GIVEN: LazyLock<Regex> = LazyLock::new(|| compiled(r"(?i)(LEONIDA_GAME_ACTIONS_RUN=)[^;]*"));
    static NAMED: LazyLock<[(Regex, &str); 6]> = LazyLock::new(|| {
        [
            (compiled(r"(PeerRemoved:).*?(\(id=|$)"), "$1 <player> $2"),
            (compiled(r"(DamageHit RX from).*?(dmg=|$)"), "$1 <player> $2"),
            (compiled(r"((?:disconnected client|unsafe summon|auto_join\.json[^:]*):).*"), "$1 <removed>"),
            (compiled(r"(Relay (?:reported|error)[ (]+\w+\)?)[: ].*"), "$1 <removed>"),
            (compiled(r"\b(peer_id|peer|id|host|from|target|prev|it)(=\(?)0x[0-9a-fA-F]+"), "$1$2<player>"),
            // Whatever else it repeats stands in quotes.
            (compiled(r"\x22[^\x22]*\x22|“[^”]*”|«[^»]*»"), "<removed>"),
        ]
    });
    let line = GIVEN.replace_all(line, "$1<removed>");
    if SAID.is_match(&line) {
        return SAID.replace(&line, "$1 <removed>").into_owned();
    }
    let lower = line.to_ascii_lowercase();
    if !["coop", "leonida_mp", "online:"].iter().any(|word| lower.contains(word)) {
        return line.into_owned();
    }
    NAMED.iter().fold(line.into_owned(), |line, (pattern, instead)| pattern.replace_all(&line, *instead).into_owned())
}

/// An invitation to a session as it is copied, typed or read out (docs/online.md, `leonida_invite::text`), the older
/// ones without a secret, and an invite to a Discord server. The letters have no I, O, 0 or 1.
fn invites(line: &str) -> String {
    // `K7M-9P2-4HTQ-XB7P`: a room's code and the session's secret, with or without its dashes, or spaces in their place.
    static WHOLE: LazyLock<Regex> = LazyLock::new(|| {
        compiled(concat!(
            r"(?i)[A-HJ-NP-Z2-9]{3}[-_\s\u{2010}-\u{2015}\u{2212}]?[A-HJ-NP-Z2-9]{3}[-_\s\u{2010}-\u{2015}\u{2212}]?",
            r"[A-HJ-NP-Z2-9]{4}[-_\s\u{2010}-\u{2015}\u{2212}]?[A-HJ-NP-Z2-9]{4}"
        ))
    });
    // `192.168.1.20:7788#4HTQ-XB7P`: an address (gone already, or a name) and the secret, whole or a part of it.
    static BEHIND: LazyLock<Regex> = LazyLock::new(|| {
        compiled(concat!(
            r"(?i)(?:<address>\s?|[\w.-]+\.[\w-]+(?::\d{1,5})?)#\s?[A-HJ-NP-Z2-9]{1,8}(?:[-_\s\u{2010}-\u{2015}\u{2212}][A-HJ-NP-Z2-9]{1,4}\b)?",
            r"|#[A-HJ-NP-Z2-9]{4}[-_\s\u{2010}-\u{2015}\u{2212}]?[A-HJ-NP-Z2-9]{4}"
        ))
    });
    // The secret alone, as the game writes it.
    static SECRET: LazyLock<Regex> = LazyLock::new(|| compiled(r"[A-HJ-NP-Z2-9]{4}-[A-HJ-NP-Z2-9]{4}"));
    // The short code alone, with what may follow it: a part of a secret, or a password.
    static CODE: LazyLock<Regex> = LazyLock::new(|| {
        compiled(r"[A-HJ-NP-Z2-9]{3}-[A-HJ-NP-Z2-9]{3}(?:-[A-HJ-NP-Z2-9]{1,8}){0,2}(?::[^\s,;)\x22]+)?")
    });
    static TOLD: LazyLock<Regex> = LazyLock::new(|| {
        compiled(concat!(
            r"(?i)\b((?:room|invite|invitation|join|code|secret)\b[\s:=#\x22']{1,4})",
            r"([A-HJ-NP-Z2-9]{3}-?[A-HJ-NP-Z2-9]{3}(?::[^\s,;)\x22]+)?|[A-HJ-NP-Z2-9]{4}-?[A-HJ-NP-Z2-9]{4})\b"
        ))
    });
    static DISCORD: LazyLock<Regex> = LazyLock::new(|| compiled(r"(?i)\bdiscord(?:\.gg|(?:app)?\.com/invite)/[\w-]+"));
    let letter = |text: &str| text.bytes().any(|b| b.is_ascii_alphabetic());
    let digit = |text: &str| text.bytes().any(|b| b.is_ascii_digit());
    // Not words of a sentence that happen to be as long: a digit among the letters, or all capitals.
    let drawn = |text: &str| letter(text) && (digit(text) || !text.bytes().any(|b| b.is_ascii_lowercase()));
    let line = replace_where(line, &WHOLE, |text, at| {
        (whole_word(text, &at) && drawn(&text[at.clone()])).then_some("<invite>")
    });
    let line = replace_where(&line, &BEHIND, |text, at| {
        let (to, secret) = text[at.clone()].split_once('#').unwrap_or_default();
        let sure = to.starts_with('<') || to.contains(':') || drawn(secret);
        (!text[at.end..].starts_with(char::is_alphanumeric) && sure).then_some("<invite>")
    });
    let line = replace_where(&line, &SECRET, |text, at| {
        (whole_word(text, &at) && letter(&text[at.clone()])).then_some("<invite>")
    });
    let line = replace_where(&line, &CODE, |text, at| {
        let hash = matches!(&text[at.clone()], "SHA-256" | "SHA-384" | "SHA-512");
        (whole_word(text, &at) && !hash).then_some("<invite>")
    });
    let line = TOLD.replace_all(&line, |found: &Captures| {
        if letter(&found[2]) && digit(&found[2]) { format!("{}<invite>", &found[1]) } else { found[0].to_owned() }
    });
    DISCORD.replace_all(&line, "<invite>").into_owned()
}

// ---------------------------------------------------------------------------
// Folders, secrets, addresses
// ---------------------------------------------------------------------------

/// What stands before a path: the start of a line, a space or a mark, or a word and its colon (not a drive's letter).
const BEFORE: &str = r"(^|[\s\x22'`=(\[{<|,;]|\w\w:)";

/// The device prefixes and namespaces Windows puts in front of a path, written as an ordinary path: `\\?\C:\...`,
/// `\??\C:\...` and `\GLOBALROOT\??\C:\...` become `C:\...`, `\\?\UNC\server\share\...` becomes
/// `\\server\share\...`, and a volume of `\Device\` or `\HarddiskVolume3` becomes `<folder>` so its folders go with
/// the others. A path written as code has each bar twice.
fn unwrap_device_paths(line: &str) -> String {
    static RULES: LazyLock<[(Regex, &str); 10]> = LazyLock::new(|| {
        let after = |pattern: &str| compiled(&format!("(?i){BEFORE}{pattern}"));
        [
            (after(r"\\+(?:\?\??|\.|GLOBAL\?\?)\\+UNC\\+"), r"${1}\\"),
            (after(r"(?:\\+(?:\?\??|GLOBAL\?\?)|\\\\+\.)\\+"), "${1}"),
            (after(r"\\*GLOBALROOT\\+"), r"${1}\"),
            // A share behind `\DosDevices\`, with or without `\??\` after it, goes straight to `\\server\share`.
            (after(r"\\*DosDevices\\+(?:\?\?\\+)?UNC\\+"), r"${1}\\"),
            // `\DosDevices\??\C:\...`: both prefixes go, so no bare `??\` is left to hide the drive.
            (after(r"\\*DosDevices\\+(?:\?\?\\+)"), "${1}"),
            (after(r"\\*DosDevices\\+"), "${1}"),
            // What `\GLOBALROOT\` before it left of `\??\UNC\...`: a share gets its two bars back, a drive loses
            // the `\??\`. Without this, `\??\` went and left `UNC\...` with no bars for the UNC rule to match.
            (after(r"\\+\?\?\\+UNC\\+"), r"${1}\\"),
            (after(r"\\+UNC\\+"), r"${1}\\"),
            (after(r"\\+\?\?\\+"), "${1}"),
            // A device such as `\Device\HarddiskVolume3` stands for a drive: its folders go, its file name stays.
            // `\\?\`, `\\.\`, `\??\`, `\GLOBALROOT\` and `\DosDevices\` before it are gone by now, leaving
            // `Device\CdRom0` with no bar; that is the device namespace in capitals. `DXGI device\buffer` is prose,
            // and a device class with a number is taken in either case.
            (
                after(
                    r"(?:\\*Volume\{[^}]+\}|\\+Device\\+[^\\/\s\x22<>|*?:]+|(?-i:Device)\\+[A-Z][^\\/\s\x22<>|*?:]*|Device\\+[A-Za-z]+\d+[\\/]|\\*HarddiskVolume\d+)",
                ),
                "${1}<folder>",
            ),
        ]
    });
    RULES.iter().fold(line.to_owned(), |line, (pattern, instead)| pattern.replace_all(&line, *instead).into_owned())
}

/// The folders of every full path but Mandy's, Windows' own and the installed programs': a file's name stays, the name
/// of a last folder goes with the others.
fn paths(line: &str) -> String {
    // A path goes on over spaces and commas, which its folders may have: up to what no path contains.
    static DRIVE: LazyLock<Regex> = LazyLock::new(|| compiled(r"(?:\b[A-Za-z]:|<folder>)[\\/]"));
    static SHARE: LazyLock<Regex> =
        LazyLock::new(|| compiled(&format!(r"{BEFORE}\\\\+[\w$-][^\\/\x22<>|*?:\t]*[\\/][^\x22<>|*?:\t]*")));
    // `//server/share/...`, as some programs write a path. It stands at the start of a line or after a mark, never
    // after a word and its colon: the `//` of `https://` is the URL's, not a share's.
    static SLASH_SHARE: LazyLock<Regex> = LazyLock::new(|| {
        compiled(r"(^|[\s\x22'`=(\[{<|,;])//+[\w$-][^\\/\x22<>|*?:\t]*[\\/][^\x22<>|*?:\t]*")
    });
    static SYSTEM: LazyLock<Regex> =
        LazyLock::new(|| compiled(r"(?i)^(?:[a-z]:)?[\\/]+(?:windows|program files(?: \(x86\))?)[\\/]"));
    // A path rooted on the current drive: `\Users\Alice\x.log`, `\Windows\a.dll`.
    static ROOTED: LazyLock<Regex> = LazyLock::new(|| {
        compiled(&format!(r"(?i){BEFORE}\\+(?:users|home|windows|program files(?: \(x86\))?)[\\/][^\x22<>|*?:\t]*"))
    });
    static FILE: LazyLock<Regex> = LazyLock::new(|| compiled(r"^[^,;]*?\.\w{1,8}(?:\W|$)"));
    // Where the sentence goes on after a name that may have spaces.
    static AFTER: LazyLock<Regex> = LazyLock::new(|| compiled(r"[,;)\]]| \(| \w+="));
    let file = |path: &str| {
        let name = path.rfind(['\\', '/']).map_or("", |at| &path[at + 1..]);
        if FILE.is_match(name) {
            format!("{FOLDER}\\{name}")
        } else {
            format!("{FOLDER}{}", AFTER.find(name).map_or("", |after| &name[after.start()..]))
        }
    };
    let mut out = String::with_capacity(line.len());
    let mut left = line;
    while let Some(start) = DRIVE.find(left) {
        let after = &left[start.end()..];
        let mut end = start.end() + after.find(['"', '<', '>', '|', '*', '?', ':', '\t']).unwrap_or(after.len());
        // The letter before a colon is the drive of the next path.
        let mut last = left[..end].chars().rev();
        let drive = last.next().is_some_and(|c| c.is_ascii_alphabetic()) && last.next().is_some_and(|c| !c.is_alphanumeric());
        if left[end..].starts_with(':') && drive {
            end -= 1;
        }
        let path = &left[start.start()..end];
        out.push_str(&left[..start.start()]);
        out.push_str(&if SYSTEM.is_match(path) { path.to_owned() } else { file(path) });
        left = &left[end..];
    }
    out.push_str(left);
    let line = out;
    let line = SHARE.replace_all(&line, |found: &Captures| {
        format!("{}{}", &found[1], file(found[0].strip_prefix(&found[1]).unwrap_or(&found[0])))
    });
    let line = SLASH_SHARE.replace_all(&line, |found: &Captures| {
        format!(
            "{}{}",
            &found[1],
            file(found[0].strip_prefix(&found[1]).unwrap_or(&found[0]))
        )
    });
    let line = ROOTED.replace_all(&line, |found: &Captures| {
        let path = found[0].strip_prefix(&found[1]).unwrap_or(&found[0]);
        format!("{}{}", &found[1], if SYSTEM.is_match(path) { path.to_owned() } else { file(path) })
    });
    crate::diagnostics::redact_user_paths(&line)
}

/// Passwords, keys and whatever is written like a token.
fn secrets(line: &str) -> String {
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        compiled(concat!(
            r"(?i)\b([\w-]*(?:token|secret|password|passwd|passphrase|api[_-]?key|authorization|cookie)s?\x22?\s*[=:]\s*)",
            r"(?:(?:bearer|basic)\s+)?(?:\x22[^\x22]*\x22|'[^']*'|[^\s,;]+)"
        ))
    });
    static SHAPED: LazyLock<Regex> = LazyLock::new(|| {
        compiled(concat!(
            // A bearer's, GitHub's, a JWT, a Discord bot's.
            r"(?i:\bbearer\s+)\S+|://[^/\s@]+@|\bgh[opsur]_\w{16,}|\bgithub_pat_\w+|\beyJ[\w-]{8,}(?:\.[\w-]+){1,2}",
            r"|\b[\w-]{20,}\.[\w-]{5,}\.[\w-]{20,}",
            // An account's number in Windows, and a GUID.
            r"|\bS-1-\d+(?:-\d+)+|\b[0-9A-Fa-f]{8}(?:-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}\b",
        ))
    });
    static LONG: LazyLock<Regex> = LazyLock::new(|| compiled(r"[\w-]{32,}"));
    static EMAIL: LazyLock<Regex> = LazyLock::new(|| compiled(r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+"));
    let line = NAMED.replace_all(line, "$1<removed>");
    let line = SHAPED.replace_all(&line, "<removed>");
    // Letters and digits mixed over a long stretch: a name made of words (LEONIDA_IN_GAME_PIPELINE_WORKERS) stays.
    let line = replace_where(&line, &LONG, |text, at| {
        let mixed = text[at].split(['_', '-']).any(|part| {
            part.len() >= 12 && part.bytes().any(|b| b.is_ascii_digit()) && part.bytes().any(|b| b.is_ascii_alphabetic())
        });
        mixed.then_some("<removed>")
    });
    EMAIL.replace_all(&line, "<e-mail>").into_owned()
}

/// Network addresses, the PC's own among them, with their port.
fn addresses(line: &str) -> String {
    static V4: LazyLock<Regex> = LazyLock::new(|| compiled(r"\d{1,3}(?:\.\d{1,3}){3}(?::\d{1,5})?"));
    static V6: LazyLock<Regex> = LazyLock::new(|| {
        compiled(concat!(
            r"\[?[0-9A-Fa-f]{0,4}(?::[0-9A-Fa-f]{0,4}){2,7}",
            r"(?:(?:\.\d{1,3}){3})?(?:%\w+)?(?:\](?::\d{1,5})?)?"
        ))
    });
    static CARD: LazyLock<Regex> = LazyLock::new(|| compiled(r"[0-9A-Fa-f]{2}(?:[:-][0-9A-Fa-f]{2}){5}"));
    let alone = |text: &str, at: &Range<usize>| {
        whole_word(text, at) && !text[..at.start].ends_with(['.', ':', '_']) && !text[at.end..].starts_with([':', '_'])
    };
    let line = replace_where(line, &V6, |text, at| {
        let found = text[at.clone()].trim_start_matches('[');
        let address = found.split([']', '%']).next().unwrap_or("");
        // `05:38:17` is an hour, `::` a path in the code.
        (alone(text, &at) && address != "::" && address.parse::<std::net::Ipv6Addr>().is_ok()).then_some("<address>")
    });
    let line = replace_where(&line, &V4, |text, at| {
        let numbers = text[at.clone()].split(':').next().unwrap_or("");
        // Four numbers are an address, but for a part of a longer number or a version (`v1.2.3.4`).
        let longer = text[..at.start].ends_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | 'v' | 'V'))
            || text[at.end..].starts_with(|c: char| c.is_ascii_digit());
        (!longer && numbers.parse::<std::net::Ipv4Addr>().is_ok()).then_some("<address>")
    });
    replace_where(&line, &CARD, |text, at| alone(text, &at).then_some("<address>"))
}

// ---------------------------------------------------------------------------
// The game's own content
// ---------------------------------------------------------------------------

/// Whether a line shows what is in the game: the instructions of a shader, or bytes of a file or of its memory (a
/// crash prints the memory its registers point at).
fn game_content(line: &str) -> bool {
    static CONTENT: LazyLock<[Regex; 4]> = LazyLock::new(|| {
        [
            // The memory a crash prints (crates/leonida-loader/src/crash.rs). The launcher's log says before each line
            // where it comes from (`[stderr] `).
            compiled(r"^(?:\[\w+\])?\s*(?:code (?:[0-9a-f]{2}\b)|stack rsp|r\w{1,2} -> )|thread-local block at"),
            // Bytes, words of memory, and long runs of either.
            compiled(concat!(
                r"(?i)\b[0-9a-f]{2}(?:[\s,]+[0-9a-f]{2}){7}\b|\b0x[0-9a-f]{6,16}(?:[\s,]+0x[0-9a-f]{6,16}){3}",
                r"|[0-9a-f]{65,}|[a-z0-9+/]{120,}"
            )),
            // The console's shader instructions with their operands.
            compiled(concat!(
                r"\b(?:s|v|ds|image|buffer|tbuffer|exp|flat|global|scratch)_[a-z0-9_]+\s+",
                r"(?:-?\|?[sv]\[?\d|exec|vcc|scc|m0|null|ttmp|0x|label|BB\d)"
            )),
            // SPIR-V, DXIL and HLSL.
            compiled(concat!(
                r"%\w+ = (?:Op[A-Z]|call |load |add |mul |f(?:add|mul|cmp) |icmp |extractvalue )|\bOp[A-Z][A-Za-z]+ %",
                r"|@dx\.op\.|\bregister\([a-z]\d|\[numthreads\(|\bcbuffer \w+"
            )),
        ]
    });
    CONTENT.iter().any(|pattern| pattern.is_match(line))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn private() -> Private {
        let names = |names: &[&str]| names.iter().map(|&n| n.to_owned()).collect();
        Private::new(
            &[
                (PathBuf::from(r"D:\Jeux de Jane (perso)\Mandy\data"), "<data>"),
                (PathBuf::from(r"C:\Users\Jane Doe\Mandy"), "<mandy>"),
                (PathBuf::from(r"E:\"), "<game>"),
                (PathBuf::new(), "<shaders>"),
            ],
            &[PathBuf::from(r"C:\Users\Jane Doe")],
            Names { user: names(&["Jane Doe", "jdoe"]), pc: names(&["DESKTOP-J4NE7"]), online: names(&["Jany"]), places: names(&["files.hidden.example"]) },
        )
    }

    fn scrubbed(text: &str) -> String {
        private().scrub(text)
    }

    /// Each text comes out as the one beside it.
    fn all(cases: &[(&str, &str)]) {
        for (text, want) in cases {
            assert_eq!(&scrubbed(text), want, "{text}");
        }
    }

    /// A PC called after its distribution, as many installers do, keeps the name of the system in a report.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_pc_called_after_its_distribution_hides_nothing() {
        let bazzite = "NAME=\"Bazzite\"\nVERSION=\"45.20261201.0 (Kinoite)\"\nID=bazzite\nID_LIKE=\"fedora\"\nVARIANT_ID=bazzite-nvidia-open\n\
                       PRETTY_NAME=\"Bazzite 45\"\nDEFAULT_HOSTNAME=\"bazzite\"\nHOME_URL=\"https://bazzite.gg\"\n";
        for name in ["bazzite", "Bazzite", "fedora", "bazzite-nvidia-open", "localhost", "steamdeck", "archlinux", "pop-os"] {
            assert!(is_everybodys(name, bazzite), "{name}");
        }
        for name in ["jerome-pc", "bazzite-of-jerome", "ubuntu", "45", "https://bazzite.gg", ""] {
            assert!(!is_everybodys(name, bazzite), "{name}");
        }
        assert!(is_everybodys("ubuntu", "ID=ubuntu\nID_LIKE=debian"));
        assert!(!is_everybodys("fedora", ""));
    }

    #[test]
    fn the_windows_user_is_taken_out_wherever_it_stands() {
        all(&[
            (r"dir=C:\Users\Jane Doe\AppData\Local\x.log", r"dir=<folder>\x.log"),
            (r#"path="C:\\Users\\Jane Doe\\Documents\\a.bin" n=1"#, r#"path="<folder>\a.bin" n=1"#),
            ("folder=c:/users/JANE DOE/cache", "folder=<folder>"),
            ("signed in as JDoe, jane doe", "signed in as <user>, <user>"),
            ("jdoes and xjdoe are other words", "jdoes and xjdoe are other words"),
            (r"C:\Users\Someone Else\x.dll", r"<folder>\x.dll"),
            ("/home/bob/x", "/home/<user>/x"),
        ]);
    }

    /// The folders of a Linux PC, as Linux writes them and as the game sees them through Wine.
    #[cfg(not(windows))]
    #[test]
    fn the_folders_of_a_linux_pc_go_too() {
        let private = Private::new(
            &[(PathBuf::from("/home/jane/Games/Mandy"), "<mandy>"), (PathBuf::from("/mnt/Disk of Jane/TheGame"), "<game>")],
            &[PathBuf::from("/home/jane")],
            Names { user: vec!["jane".into()], pc: vec!["tower-7".into()], ..Names::default() },
        );
        for (text, want) in [
            ("run /home/jane/Games/Mandy/leonida.exe", "run <mandy>/leonida.exe"),
            (r"run Z:\home\jane\Games\Mandy\leonida.exe", r"run <mandy>\leonida.exe"),
            ("dir=/mnt/Disk of Jane/TheGame/x.rpf", "dir=<game>/x.rpf"),
            ("on tower-7, by Jane", "on <pc>, by <user>"),
        ] {
            assert_eq!(private.scrub(text), want, "{text}");
        }
        for text in ["/home/jane/Photos/a.png", r"Z:\home\jane\Photos\a.png", "/mnt/Disk of Jane/a.log"] {
            assert!(!private.scrub(text).to_lowercase().contains("jane"), "{}", private.scrub(text));
        }
    }

    // A path of Windows is taken apart by Windows alone.
    #[cfg(windows)]
    #[test]
    fn the_folders_go_and_the_file_names_stay() {
        all(&[
            // A folder the launcher knows, and the ones above it.
            (r"d:\jeux de jane (perso)\mandy\DATA\7952987A\crashes.log", r"<data>\7952987A\crashes.log"),
            (r"C:/Users/Jane Doe/Mandy\bin/dlss, 3 files", r"<mandy>\bin/dlss, 3 files"),
            (r"C:\Users\Jane Doe\Mandy2\a.log", r"<folder>\a.log"),
            (r"D:/Jeux de Jane (perso)/other, 3 files", "<folder>, 3 files"),
            (r"D:\Jeux de Jane (perso)", "<folder>"),
            // One it does not know, with spaces, commas and brackets.
            (r"loaded F:\Photos, Jane (2)\mods\x.dll (Windows' own)", r"loaded <folder>\x.dll (Windows' own)"),
            (
                r"NGX core G:\a b\c.dll, model folder H:/d/e/dlss, preset K",
                r"NGX core <folder>\c.dll, model folder <folder>, preset K",
            ),
            (r"read dir=F:\Jane Roe entries=74532 (F:\Jane Roe)", "read dir=<folder> entries=74532 (<folder>)"),
            (r"C:\WINDOWS\a.dll and F:\Jane\b.dll", r"C:\WINDOWS\a.dll and <folder>\b.dll"),
            (r"from \\JANE-NAS\share\films\a.log", r"from <folder>\a.log"),
            // Windows' and the programs' own say nothing of the player.
            (r"C:\WINDOWS\SYSTEM32\WINMM.dll (Windows' own)", r"C:\WINDOWS\SYSTEM32\WINMM.dll (Windows' own)"),
            (r"C:\Program Files\NVIDIA Corporation\x.dll", r"C:\Program Files\NVIDIA Corporation\x.dll"),
            // Windows device prefixes and the device namespace hide the same paths.
            (r"\\?\UNC\fileserver\share\Alice\secret.ini", r"<folder>\secret.ini"),
            (r"\??\UNC\fileserver\share\Alice\secret.ini", r"<folder>\secret.ini"),
            (r"\\?\unc\fileserver\share\Alice\secret.ini", r"<folder>\secret.ini"),
            (r"\\?\C:\Users\Alice\AppData\Local\x.log", r"<folder>\x.log"),
            (r"\\.\C:\Users\Alice\AppData\Local\x.log", r"<folder>\x.log"),
            (r"\??\C:\Users\Alice\AppData\Local\x.log", r"<folder>\x.log"),
            (r"\Device\HarddiskVolume3\Users\Alice\secret.ini", r"<folder>\secret.ini"),
            (r"\GLOBALROOT\Device\HarddiskVolume3\Users\Alice\secret.ini", r"<folder>\secret.ini"),
            (r"\\?\GLOBALROOT\Device\HarddiskVolume3\Users\Alice\secret.ini", r"<folder>\secret.ini"),
            (r"\DosDevices\C:\Users\Alice\secret.ini", r"<folder>\secret.ini"),
            (r"\Users\Alice\secret.ini", r"<folder>\secret.ini"),
            (r"\Windows\System32\winmm.dll", r"\Windows\System32\winmm.dll"),
            (r"\GLOBAL??\UNC\fileserver\share\Alice\secret.ini", r"<folder>\secret.ini"),
            (r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\Alice\secret.ini", r"<folder>\secret.ini"),
            // After a word and its colon, in angle brackets, and as Rust writes a path between quotes.
            (r"error:\\?\UNC\fileserver\share\Alice\secret.ini", r"error:<folder>\secret.ini"),
            (r"opening:\\fileserver\share\Alice\x.ini", r"opening:<folder>\x.ini"),
            (r"in <\\?\C:\Users\Alice\x.ini>", r"in <<folder>\x.ini>"),
            (r#"open "\\\\?\\UNC\\fileserver\\share\\Alice\\secret.ini" failed"#, r#"open "<folder>\secret.ini" failed"#),
            (r#"path="\\\\fileserver\\share\\Alice\\x.ini""#, r#"path="<folder>\x.ini""#),
            (r#"path="\\\\?\\D:\\Films\\Alice\\x.mkv""#, r#"path="<folder>\x.mkv""#),
            (r#"path="C:\\Windows\\System32\\winmm.dll""#, r#"path="C:\\Windows\\System32\\winmm.dll""#),
            // Words of a sentence, and what is no path.
            ("waits for the device/adapter queue", "waits for the device/adapter queue"),
            (r"DXGI device\buffer, 3 of them", r"DXGI device\buffer, 3 of them"),
            (r"D:\a\.\b.txt", r"<folder>\b.txt"),
            // A known folder keeps its replacement under a device prefix.
            (r"\\?\D:\Jeux de Jane (perso)\Mandy\DATA\7952987A\crashes.log", r"<data>\7952987A\crashes.log"),
            (r"\\?\C:\Users\Jane Doe\Mandy\bin\dlss, 3 files", r"<mandy>\bin\dlss, 3 files"),
            (r#""\\\\?\\C:\\Users\\Jane Doe\\Mandy\\bin\\dlss""#, r#""<mandy>\\bin\\dlss""#),
            (r"\\?\C:\WINDOWS\SYSTEM32\WINMM.dll", r"C:\WINDOWS\SYSTEM32\WINMM.dll"),
            // Controls: ordinary paths, URLs, relative paths and version strings are unchanged by the new rules.
            (r"\\fileserver\share\Alice\secret.ini", r"<folder>\secret.ini"),
            (r"C:\Users\Alice\AppData\Local\x.log", r"<folder>\x.log"),
            ("https://example.org/users/Alice/x", "https://example.org/users/Alice/x"),
            (r"data\users\Alice\secret.ini", r"data\users\Alice\secret.ini"),
            ("driver 32.0.16.2140, Windows 10.0.26300.8000, plugin v2.9.0.0", "driver 32.0.16.2140, Windows 10.0.26300.8000, plugin v2.9.0.0"),
        ]);
    }

    /// `\GLOBALROOT\??\C:\...` names a drive like `\??\C:\...`: what is left of `\??\` must not hide it.
    #[test]
    fn globalroot_paths_before_a_drive_are_unwrapped() {
        all(&[
            (
                r"shader cache: \GLOBALROOT\??\C:\Users\Alice\AppData\Local\Mandy\cache\dx.bin missing",
                r"shader cache: <folder>\dx.bin missing",
            ),
            (
                r"\GLOBALROOT\??\C:\Users\Alice\AppData\Roaming\Mandy",
                r"<folder>",
            ),
            (
                r#""\\GLOBALROOT\\??\\C:\\Users\\Alice\\x.ini""#,
                r#""<folder>\x.ini""#,
            ),
            // Controls: an ordinary drive path, and the forms `\??\C:\...` already knew.
            (
                r"shader cache: C:\Users\Alice\AppData\Local\Mandy\cache\dx.bin missing",
                r"shader cache: <folder>\dx.bin missing",
            ),
            (r"\??\C:\Users\Alice\AppData\Local\x.log", r"<folder>\x.log"),
            (
                r"\GLOBALROOT\Device\HarddiskVolume3\Users\Alice\secret.ini",
                r"<folder>\secret.ini",
            ),
        ]);
    }

    /// A volume named by number, after a device prefix or without one, hides the folders of a drive as `\Device\` does.
    #[test]
    fn harddisk_volume_numbers_stand_for_a_drive() {
        all(&[
            (r"\\?\HarddiskVolume3\Users\Alice\x.ini", r"<folder>\x.ini"),
            (r"\\.\HarddiskVolume3\Users\Alice\x.ini", r"<folder>\x.ini"),
            (r"\??\HarddiskVolume3\Users\Alice\x.ini", r"<folder>\x.ini"),
            (r"\\?\HarddiskVolume10\Users\Alice\x.ini", r"<folder>\x.ini"),
            (
                r"\GLOBALROOT\??\HarddiskVolume3\Users\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            // Controls: the device name itself still stands for a drive, and ordinary paths still go.
            (
                r"\Device\HarddiskVolume3\Users\Alice\secret.ini",
                r"<folder>\secret.ini",
            ),
            (r"C:\Users\Alice\x.ini", r"<folder>\x.ini"),
        ]);
    }

    /// `\Device\HarddiskVolume3` behind a prefix that is stripped first: what is left has no leading bar to match.
    #[test]
    fn device_volumes_behind_a_stripped_prefix_stand_for_a_drive() {
        all(&[
            (
                r"\\?\Device\HarddiskVolume3\Users\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"\\.\Device\HarddiskVolume3\Users\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"\??\Device\HarddiskVolume3\Users\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"\\?\Device\HarddiskVolume12\Users\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"error: \\?\Device\HarddiskVolume3\Users\Alice\x.ini",
                r"error: <folder>\x.ini",
            ),
            (
                r#"path="\\\\?\\Device\\HarddiskVolume3\\Users\\Alice\\x.ini""#,
                r#"path="<folder>\x.ini""#,
            ),
            // Controls: with `GLOBALROOT` in front, without a prefix, a named volume and a URL keep their behaviour.
            (
                r"\\?\GLOBALROOT\Device\HarddiskVolume3\Users\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"\GLOBALROOT\Device\HarddiskVolume3\Users\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"\Device\HarddiskVolume3\Users\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\Users\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                "https://example.org/users/Alice/x.ini",
                "https://example.org/users/Alice/x.ini",
            ),
            (r"\\?\C:\Users\Alice\x.ini", r"<folder>\x.ini"),
        ]);
    }

    /// A share written with forward slashes is a share too; the `//` of a URL is not.
    #[test]
    fn forward_slash_shares_are_taken_out_but_urls_are_not() {
        all(&[
            (r"//fileserver/share/Alice/x.ini", r"<folder>\x.ini"),
            (
                r"see //fileserver/share/Alice/x.ini now",
                r"see <folder>\x.ini now",
            ),
            (
                r"path=//fileserver/share/Alice/x.ini",
                r"path=<folder>\x.ini",
            ),
            // Controls: backslash shares, ordinary drive paths, and URLs of every scheme shape.
            (
                r"\\fileserver\share\Alice\secret.ini",
                r"<folder>\secret.ini",
            ),
            (r"C:\Users\Alice\AppData\Local\x.log", r"<folder>\x.log"),
            (
                "https://example.org/users/Alice/x",
                "https://example.org/users/Alice/x",
            ),
            (
                "https://example.org/fileserver/share/Alice/x.ini",
                "https://example.org/fileserver/share/Alice/x.ini",
            ),
            (
                "see http://example.org/users/Alice/x.ini now",
                "see http://example.org/users/Alice/x.ini now",
            ),
            (
                "HTTPS://example.org/users/Alice/x",
                "HTTPS://example.org/users/Alice/x",
            ),
            (
                "git+https://example.org/users/Alice/x.git",
                "git+https://example.org/users/Alice/x.git",
            ),
            (
                "ftp://fileserver/share/Alice/x.ini",
                "ftp://fileserver/share/Alice/x.ini",
            ),
        ]);
    }

    /// Where else the launcher looks for Mandy is not in the repository: not in a report either.
    #[test]
    fn the_other_places_of_the_address_book_are_taken_out() {
        for text in ["https://files.hidden.example/mandy/where-is-mandy.json", "dns error for FILES.hidden.example: none"] {
            let out = scrubbed(text);
            assert!(!out.to_lowercase().contains("hidden.example"), "{out}");
        }
    }

    #[test]
    fn the_name_of_the_pc_is_taken_out() {
        all(&[("host desktop-j4ne7: ready", "host <pc>: ready"), ("DESKTOP-J4NE77", "DESKTOP-J4NE77")]);
    }

    #[test]
    fn network_addresses_are_taken_out() {
        all(&[
            ("listening on 192.168.1.167:7788.", "listening on <address>."),
            ("from 8.8.8.8 to 10.0.0.1", "from <address> to <address>"),
            ("peer [2001:db8::1]:7788 joined", "peer <address> joined"),
            ("at fe80::1ff:fe23:4567:890a%12, up", "at <address>, up"),
            ("mapped ::ffff:192.168.1.5 seen", "mapped <address> seen"),
            ("peer_192.168.1.5, udp192.168.1.5/24", "peer_<address>, udp<address>/24"),
            ("card 00:1A:2b:3c:4D:5e and 00-1a-2b-3c-4d-5e", "card <address> and <address>"),
        ]);
        // Hours, versions, paths of the code and offsets are none.
        for text in [
            "2026-12-22T05:38:17.836804Z  INFO leonida_gpu::host: 23.8 fps",
            "driver 32.0.16.2140, Windows 10.0.26300.8000, plugin v2.9.0.0",
            "RT-HOST 32ed072b9f845048: 1 sites, mods::fade, std::fs, a :: b",
            "leonida-image-b99f876b74d4a77f.dll+0x23cf683",
        ] {
            assert_eq!(scrubbed(text), text);
        }
    }

    /// The invitations of docs/online.md, as they are copied, typed and read out: nothing of the code nor of the secret
    /// is left, whatever stands around.
    #[test]
    fn invitations_are_taken_out_in_every_form() {
        all(&[
            // With a code.
            ("room K7M-9P2-4HTQ-XB7P is open", "room <invite> is open"),
            ("pasted k7m9p24htqxb7p.", "pasted <invite>."),
            ("read K7M 9P2 4HTQ XB7P", "read <invite>"),
            ("read k7m 9p2 4htq xb7p, then", "read <invite>, then"),
            ("dashes K7M\u{2013}9P2\u{2013}4HTQ\u{2013}XB7P", "dashes <invite>"),
            ("underscores K7M_9P2_4HTQXB7P", "underscores <invite>"),
            ("no digit in it KXM-QPR-HTQW-XBTP", "no digit in it <invite>"),
            // Direct.
            ("at 192.168.1.20:7788#4HTQ-XB7P", "at <invite>"),
            ("at 192.168.1.20#4htq-xb7p now", "at <invite> now"),
            ("at 192.168.1.20:9000#4HTQXB7P", "at <invite>"),
            ("at [2001:db8::1]:7788#4HTQ-XB7P", "at <invite>"),
            ("at jane.example.net:7788#4HTQ-XB7P", "at <invite>"),
            // The relay on the host's PC.
            ("ip 192.168.1.40:27019 K7M-9P2-4HTQ-XB7P", "ip <address> <invite>"),
            // A part of one, and the secret alone.
            ("cut K7M-9P2-4HTQ", "cut <invite>"),
            ("cut 192.168.1.20:7788#4HTQ", "cut <invite>"),
            ("shown 4HTQ-XB7P, #4HTQ-XB7P and #4HTQXB7P", "shown <invite>, <invite> and <invite>"),
            ("the secret: 4htqxb7p", "the secret: <removed>"),
            // Six letters before it could be the code.
            ("secret 4htqxb7p", "<invite>"),
            // The older ones.
            ("room K7M-9P2 is open", "room <invite> is open"),
            ("join K7M-9P2:hunter2, now", "join <invite>, now"),
            ("invite code: K7M9P2", "invite code: <invite>"),
            ("Advanced options: X=1; LEONIDA_GAME_ACTIONS_RUN=online join: hi; Y=2", "Advanced options: X=1; LEONIDA_GAME_ACTIONS_RUN=<removed>; Y=2"),
            ("then online join: anything at all", "then online join <removed>"),
            // Discord's.
            ("see https://discord.gg/GrandTheftPC now", "see https://<invite> now"),
        ]);
        // What the log says beside them.
        for text in [
            "SHA-256, exit code 222222, code ABCDEF",
            "  #0  leonida-image-b99f876b74d4a77f.dll+0x23cf683",
            "  #12 KERNEL32.DLL+0x2dda7",
            "they can use them here and then the game ends",
            "222 333 4444 5555, 2222-3333, 24576x4096",
            "RT-HOST 32ed072b9f845048: 1 sites as host ray queries, in place of the walks",
            "issue #3345, panicked at host.rs:1204:9",
        ] {
            assert_eq!(scrubbed(text), text);
        }
    }

    #[test]
    fn the_names_of_players_are_taken_out() {
        all(&[
            ("name shown: Jany", "name shown: <player>"),
            (r#"INFO leonida_coop::coop: a word from "Zoé": hello"#, "INFO leonida_coop::coop: a word from <removed>: hello"),
            ("janya and Janyx", "janya and Janyx"),
            (
                r#"Leonida: game actions: online status: Ok("Bob et Zoé · 192.168.1.167:7788")"#,
                "Leonida: game actions: online status: <removed>",
            ),
            (
                "INFO x: [COOP] PeerRemoved: Bob was kicked from the lobby. (id=0x1f)",
                "INFO x: [COOP] PeerRemoved: <player> (id=<player>)",
            ),
            ("[COOP] DamageHit RX from Bob dmg=3.0 tag=0x1", "[COOP] DamageHit RX from <player> dmg=3.0 tag=0x1"),
            ("[COOP] Relay reported RoomFull (Bob's room) — disconnecting", "[COOP] Relay reported RoomFull <removed>"),
            ("[COOP] Relay error (Other): Bob says", "[COOP] Relay error (Other) <removed>"),
            ("[COOP] Joined a room via relay (host=0xabc, peers=2)", "[COOP] Joined a room via relay (host=<player>, peers=2)"),
        ]);
        assert_eq!(online_name("port = 7788\nname = Jany \n").as_deref(), Some("Jany"));
        assert_eq!(online_name("port = 7788"), None);
    }

    #[test]
    fn what_looks_like_a_token_is_taken_out() {
        all(&[
            ("token=abc, next", "token=<removed>, next"),
            (r#"{"access_token": "a b c", "n": 1}"#, r#"{"access_token": <removed>, "n": 1}"#),
            ("Authorization: Bearer abc.def", "Authorization: <removed>"),
            ("sent Bearer abc.def", "sent <removed>"),
            ("LEONIDA_API_KEY=xyz", "LEONIDA_API_KEY=<removed>"),
            ("id 87bd72fa2e099f925a9e1e1192a0f655 seen", "id <removed> seen"),
            ("{3F2504E0-4F89-11D3-9A0C-0305E82C3301}", "{<removed>}"),
            ("S-1-5-21-3623811015-3361044348-30300820-1013", "<removed>"),
            ("write to jane.doe@example.org!", "write to <e-mail>!"),
            ("GET https://jane:pw@example.org/x", "GET https<removed>example.org/x"),
        ]);
        // Put together here, so that no file holds a token's shape: GitHub's, a web token, a Discord bot's.
        let made = [
            ["gh", "p_", "abcdefghij0123456789"].concat(),
            ["eyJhbGciOiJIUzI1NiJ9", "eyJzdWIiOiIxIn0", "c2lnbmF0dXJl"].join("."),
            ["x".repeat(24), "y".repeat(6), "z".repeat(27)].join("."),
        ];
        for token in made {
            assert_eq!(scrubbed(&format!("a {token} b")), "a <removed> b");
        }
        for text in ["LEONIDA_IN_GAME_PIPELINE_WORKERS=5", "commit cfd4005f9861", "LEONIDA_DESCRIPTOR_COARSE_STRIPES_V2"] {
            assert_eq!(scrubbed(text), text);
        }
    }

    #[test]
    fn the_games_own_content_is_left_out() {
        for line in [
            "  code 48 8b 01 ff 50 08",
            "  stack rsp+0x00: 0x0000000000000001 off-stack",
            "  rax -> 0x1234: 0x1 0x2",
            "  the title's thread-local block at 0x12, +0x180 to +0x1c8: 0x0",
            "words 0x7ff612345678 0x7ff612345679, 0x7ff61234567a 0x7ff61234567b",
            "data: 0F 01 FC 90 90 90 90 90",
            "  s_mov_b32 s0, 0x3f800000",
            "translate failed at v_mad_f32 v1, v2, v3, v4: unknown",
            "00000010: image_sample v[0:3], v[4:5]",
            "%12 = OpFMul %float %10 %11",
            "  %5 = call %dx.types.Handle @dx.op.createHandle(i32 57)",
            "Texture2D t : register(t0);",
            "cbuffer Frame {",
        ] {
            assert_eq!(scrubbed(line), "[game data left out]", "{line}");
            // As the launcher's log has it.
            assert_eq!(scrubbed(&format!("[stderr] {line}")), "[game data left out]", "{line}");
        }
        assert_eq!(scrubbed("a\n  code 48 8b 01\n  code 48\nb\n"), "a\n[game data left out]\nb\n");
        for line in [
            "leonida: unhandled exception 0xc0000005 at game.dll+0x23cf683 (write 0x0: nothing mapped there)",
            "  rax 0x7ff612345678 rbx 0x7ff612345678 rcx 0x7ff612345678 rdx 0x7ff612345678 rsi 0x0",
            "  #0  leonida-image-b99f876b74d4a77f.dll+0x23cf683",
            "  title said: Assertion failed: count < 16",
            "frame times over 5.1 s, 122 frames: median 38.6 ms, 95th percentile 60.7, 99th 90.0",
        ] {
            assert_eq!(scrubbed(line), line);
            let logged = format!("[stderr] {line}");
            assert_eq!(scrubbed(&logged), logged);
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_name_with_accents_is_known_when_they_were_lost() {
        let names = Names { user: vec!["Jérôme".into()], ..Names::default() };
        let private = Private::new(&[(PathBuf::from(r"D:\Été\Mandy"), "<mandy>")], &[], names);
        for text in ["Jérôme", "JÉRÔME", "J\u{fffd}r\u{fffd}me", "J\u{fffd}\u{fffd}r\u{fffd}\u{fffd}me"] {
            assert_eq!(private.scrub(&format!("by {text}.")), "by <user>.", "{text}");
        }
        assert_eq!(private.scrub("D:\\\u{fffd}t\u{fffd}\\Mandy\\a.log"), "<mandy>\\a.log");
    }

    #[test]
    fn a_common_name_does_not_empty_the_log() {
        let names = Names { user: vec!["Game".into(), "PC".into(), " ".into()], ..Names::default() };
        let private = Private::new(&[], &[], names);
        assert_eq!(private.scrub("the game on this PC"), "the game on this PC");
        assert_eq!(private.scrub(""), "");
    }

    /// A share behind `\GLOBALROOT\` or `\DosDevices\`: the stripped `\??\` left `UNC\` with no bars to match.
    #[test]
    fn namespaces_before_unc_shares_are_unwrapped() {
        all(&[
            (
                r"\GLOBALROOT\??\UNC\server\share\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"\globalroot\??\unc\server\share\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"\\?\GLOBALROOT\??\UNC\server\share\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r#"path="\\GLOBALROOT\\??\\UNC\\server\\share\\Alice\\x.ini""#,
                r#"path="<folder>\x.ini""#,
            ),
            (
                r"\GLOBALROOT\??\UNC\localhost\C$\Users\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"\DosDevices\??\UNC\server\share\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"\\?\DosDevices\??\UNC\server\share\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"\dosdevices\??\unc\server\share\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (r"\DosDevices\??\C:\Users\Alice\x.ini", r"<folder>\x.ini"),
            // Controls: the forms already safe, and a URL whose `//` is not a share.
            (r"\\?\UNC\localhost\C$\Users\Alice\x.ini", r"<folder>\x.ini"),
            (r"\??\UNC\server\share\Alice\x.ini", r"<folder>\x.ini"),
            (
                "https://example.org/users/Alice/x.ini",
                "https://example.org/users/Alice/x.ini",
            ),
        ]);
    }

    /// The devices of `\Device\`, not only `HarddiskVolumeN`, behind a prefix that is stripped before the rule runs.
    #[test]
    fn other_device_names_behind_a_stripped_prefix_stand_for_a_drive() {
        all(&[
            (r"\\?\Device\CdRom0\Users\Alice\x.ini", r"<folder>\x.ini"),
            (r"\\.\Device\CdRom0\Users\Alice\x.ini", r"<folder>\x.ini"),
            (r"\??\Device\CdRom0\Users\Alice\x.ini", r"<folder>\x.ini"),
            (
                r"\GLOBALROOT\??\Device\Tcp\Users\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"opening \\?\Device\HarddiskVolume3\Users\Alice\x.ini failed",
                r"opening <folder>\x.ini failed",
            ),
            // Controls: the device namespace itself, the numberless device, and prose with `device\`.
            (r"\Device\CdRom0\Users\Alice\x.ini", r"<folder>\x.ini"),
            (
                r"\Device\HarddiskVolume3\Users\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"Device\HarddiskVolume3\Users\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"\\?\Volume{12345678-1234-1234-1234-123456789abc}\Users\Alice\x.ini",
                r"<folder>\x.ini",
            ),
            (
                r"DXGI device\buffer, 3 of them",
                r"DXGI device\buffer, 3 of them",
            ),
            (
                r"waits for the device/adapter queue",
                r"waits for the device/adapter queue",
            ),
            (
                "https://example.org/users/Alice/x.ini",
                "https://example.org/users/Alice/x.ini",
            ),
        ]);
    }
}
