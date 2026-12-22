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

use crate::config::Config;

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
}

/// A folder of the player.
const FOLDER: &str = "<folder>";

/// The drive and the names of a full path, ready for a pattern; `None` for a drive alone and for no path.
fn parts(folder: &Path) -> Option<Vec<String>> {
    let parts: Vec<String> = folder
        .components()
        .filter_map(|part| match part {
            Component::Prefix(prefix) => Some(regex::escape(&prefix.as_os_str().to_string_lossy())),
            Component::Normal(name) => Some(regex::escape(&name.to_string_lossy())),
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
        Self::new(
            &mandy,
            &own,
            Names {
                user: var("USERNAME")
                    .into_iter()
                    .chain(home.and_then(|home| Some(home.file_name()?.to_string_lossy().into_owned())))
                    .collect(),
                pc: ["COMPUTERNAME", "USERDOMAIN"].into_iter().filter_map(var).collect(),
                online: std::fs::read_to_string(online).ok().as_deref().and_then(online_name).into_iter().collect(),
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
        // The game and Windows write the same folder with either bar, or two of them.
        let folders = ours
            .iter()
            .chain(&above)
            .map(|(parts, name)| (compiled(&format!(r"(?i){}", parts.join(r"[\\/]+"))), *name))
            .collect();
        let word = |name: &String, any_case: bool| {
            let name = name.trim();
            (name.chars().count() >= 3 && !COMMON.contains(&name.to_lowercase().as_str()))
                .then(|| compiled(&format!("{}{}", if any_case { "(?i)" } else { "" }, regex::escape(name))))
        };
        let user = names.user.iter().filter_map(|name| Some((word(name, true)?, "<user>")));
        let pc = names.pc.iter().filter_map(|name| Some((word(name, true)?, "<pc>")));
        let online = names.online.iter().filter_map(|name| Some((word(name, false)?, "<player>")));
        Self { folders, names: user.chain(pc).chain(online).collect() }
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

/// `text` with each match of `pattern` that `instead` has something for replaced by it.
fn replace_where<'a>(text: &str, pattern: &Regex, instead: impl Fn(&str, Range<usize>) -> Option<&'a str>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for found in pattern.find_iter(text) {
        if let Some(instead) = instead(text, found.range()) {
            out.push_str(&text[copied..found.start()]);
            out.push_str(instead);
            copied = found.end();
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
    static STATUS: LazyLock<Regex> = LazyLock::new(|| compiled(r"(?i)(game actions: online [\w -]+:).*"));
    static NAMED: LazyLock<[(Regex, &str); 5]> = LazyLock::new(|| {
        [
            (compiled(r"(PeerRemoved:).*?(\(id=|$)"), "$1 <player> $2"),
            (compiled(r"(DamageHit RX from).*?(dmg=|$)"), "$1 <player> $2"),
            (compiled(r"((?:disconnected client|unsafe summon|auto_join\.json[^:]*):).*"), "$1 <removed>"),
            (compiled(r"(Relay (?:reported|error)[ (]+\w+\)?)[: ].*"), "$1 <removed>"),
            (compiled(r"\b(peer_id|peer|id|host|from|target|prev|it)(=\(?)0x[0-9a-fA-F]+"), "$1$2<player>"),
        ]
    });
    if STATUS.is_match(line) {
        return STATUS.replace(line, "$1 <removed>").into_owned();
    }
    if !line.to_ascii_lowercase().contains("coop") {
        return line.to_owned();
    }
    NAMED.iter().fold(line.to_owned(), |line, (pattern, instead)| pattern.replace_all(&line, *instead).into_owned())
}

/// A room's code (`K7M-9P2`, with what may follow it) and an invite to a Discord server.
fn invites(line: &str) -> String {
    static CODE: LazyLock<Regex> =
        LazyLock::new(|| compiled(r"[A-HJ-NP-Z2-9]{3}-[A-HJ-NP-Z2-9]{3}(?::[^\s,;)\x22]+)?"));
    static TOLD: LazyLock<Regex> =
        LazyLock::new(|| compiled(r"\b((?i:room|invite|invitation|join|code)\b[\s:=#\x22']{1,4})([A-HJ-NP-Z2-9]{6})\b"));
    static DISCORD: LazyLock<Regex> =
        LazyLock::new(|| compiled(r"(?i)\bdiscord(?:\.gg|(?:app)?\.com/invite)/[\w-]+"));
    let line = replace_where(line, &CODE, |text, at| {
        let hash = matches!(&text[at.clone()], "SHA-256" | "SHA-384" | "SHA-512");
        (whole_word(text, &at) && !hash).then_some("<invite>")
    });
    let line = TOLD.replace_all(&line, |found: &Captures| {
        let code = &found[2];
        let one = code.bytes().any(|b| b.is_ascii_alphabetic()) && code.bytes().any(|b| b.is_ascii_digit());
        if one { format!("{}<invite>", &found[1]) } else { found[0].to_owned() }
    });
    DISCORD.replace_all(&line, "<invite>").into_owned()
}

// ---------------------------------------------------------------------------
// Folders, secrets, addresses
// ---------------------------------------------------------------------------

/// The folders of every full path but Mandy's, Windows' own and the installed programs': a file's name stays, the name
/// of a last folder goes with the others.
fn paths(line: &str) -> String {
    // A path goes on over spaces and commas, which its folders may have: up to what no path contains.
    static DRIVE: LazyLock<Regex> = LazyLock::new(|| compiled(r"(?:\b[A-Za-z]:|<folder>)[\\/]"));
    static SHARE: LazyLock<Regex> =
        LazyLock::new(|| compiled(r"(^|[\s\x22'=(\[])\\\\[\w$-][^\\/\x22<>|*?:\t]*[\\/][^\x22<>|*?:\t]*"));
    static SYSTEM: LazyLock<Regex> =
        LazyLock::new(|| compiled(r"(?i)^[a-z]:[\\/]+(?:windows|program files(?: \(x86\))?)[\\/]"));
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
            r"(?i:\bbearer\s+)\S+|\bgh[opsur]_\w{16,}|\bgithub_pat_\w+|\beyJ[\w-]{8,}(?:\.[\w-]+){1,2}",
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
    let line = replace_where(line, &V4, |text, at| {
        let numbers = text[at.clone()].split(':').next().unwrap_or("");
        (alone(text, &at) && numbers.parse::<std::net::Ipv4Addr>().is_ok()).then_some("<address>")
    });
    let line = replace_where(&line, &V6, |text, at| {
        let found = text[at.clone()].trim_start_matches('[');
        let address = found.split([']', '%']).next().unwrap_or("");
        // `05:38:17` is an hour, `::` a path in the code.
        (alone(text, &at) && address != "::" && address.parse::<std::net::Ipv6Addr>().is_ok()).then_some("<address>")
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
            // The memory a crash prints (crates/leonida-loader/src/crash.rs).
            compiled(r"^\s*(?:code (?:[0-9a-f]{2}\b)|stack rsp|r\w{1,2} -> )|thread-local block at"),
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
                r"|@dx\.op\.|\bregister\([a-z]\d|\[numthreads\(|^\s*cbuffer "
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
            Names { user: names(&["Jane Doe", "jdoe"]), pc: names(&["DESKTOP-J4NE7"]), online: names(&["Jany"]) },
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
        ]);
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
            ("card 00:1A:2b:3c:4D:5e and 00-1a-2b-3c-4d-5e", "card <address> and <address>"),
        ]);
        // Hours, versions, paths of the code and offsets are none.
        for text in [
            "2026-12-22T05:38:17.836804Z  INFO leonida_gpu::host: 23.8 fps",
            "driver 32.0.16.2140, Windows 10.0.26300.8000",
            "RT-HOST 32ed072b9f845048: 1 sites, mods::fade, std::fs, a :: b",
            "leonida-image-b99f876b74d4a77f.dll+0x23cf683",
        ] {
            assert_eq!(scrubbed(text), text);
        }
    }

    #[test]
    fn invites_are_taken_out() {
        all(&[
            ("room K7M-9P2 is open", "room <invite> is open"),
            ("join K7M-9P2:hunter2, now", "join <invite>, now"),
            ("invite code: K7M9P2", "invite code: <invite>"),
            ("see https://discord.gg/GrandTheftPC now", "see https://<invite> now"),
            ("SHA-256, exit code 222222, code ABCDEF", "SHA-256, exit code 222222, code ABCDEF"),
        ]);
    }

    #[test]
    fn the_names_of_players_are_taken_out() {
        all(&[
            ("name shown: Jany", "name shown: <player>"),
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
        ] {
            assert_eq!(scrubbed(line), "[game data left out]", "{line}");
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
        }
    }

    #[test]
    fn a_common_name_does_not_empty_the_log() {
        let names = Names { user: vec!["Game".into(), "PC".into(), " ".into()], ..Names::default() };
        let private = Private::new(&[], &[], names);
        assert_eq!(private.scrub("the game on this PC"), "the game on this PC");
        assert_eq!(private.scrub(""), "");
    }
}
