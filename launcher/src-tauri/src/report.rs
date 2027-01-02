//! A bug report the player sends to the team: after a crash, or from PC SETUP's help card. Nothing leaves without a press
//! of Send, and the window shows what will, word for word. `tools/live-count/README.md` ("Bug reports") has the relay
//! and the format.
//!
//! Sent: the version, which bug it is, the PC in a few lines, the last game's log without its middle (`report_log.rs`; at
//! its end the native engine's crash, `native_engine::Crash`, and the lines on slowness of two mods' logs, `slow_mods.rs`), and
//! what the player wrote.
//! What names the player or belongs to the game is taken out first (`scrub.rs`). The report shown is kept here and is
//! the one sent. A development build builds it and shows it, but sends nothing (`live_count::released`); a launcher built
//! without the relay's address (`address_book::relay`) can only save it as a file ([`can_send`]).

use std::{
    fs,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};

use crate::{
    address_book,
    config::Config,
    device_removed,
    diagnostics::{self, PcFacts},
    live_count, my_reports, native_engine, pcsetup,
    process::Kind,
    report_log::Run,
    scrub::Private,
    settings::{self, Values},
    slow_mods,
    updater,
};

/// At the relay.
const PATH: &str = "v1/report";
const TIMEOUT: Duration = Duration::from_secs(15);
/// `{"number":3,"key":"..."}` and some room.
const MAX_ANSWER: u64 = 256;
/// `{"said":"..."}`, each of its 300 characters escaped.
const MAX_BANNED: u64 = 4 * 1024;

// The relay's limits (`tools/live-count/src/reports.js`), in UTF-16 units as it counts them. It would cut what is longer:
// cut here, the window shows what arrives.
const MAX_REPORT: usize = 200_000;
const MAX_LOG: usize = 150_000;
/// [`Report::bug`] of one the player makes by hand.
const BY_HAND: &str = "manual";
const MAX_BUG: usize = 80;
const MAX_TITLE: usize = 90;
const MAX_PC: usize = 800;
pub(crate) const MAX_SAID: usize = 900;
/// Kept free in the whole for what the player writes, each character of it escaped, and the names of the fields.
const ROOM: usize = 2 * MAX_SAID + 500;

/// The report as the window shows it, before what the player adds.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    v: String,
    /// What tells one bug from another, the same on every PC.
    bug: String,
    title: String,
    pc: String,
    log: String,
}

impl Report {
    /// It is on a crash, not made by hand.
    pub fn is_crash(&self) -> bool {
        self.bug != BY_HAND
    }

    pub fn bug(&self) -> &str {
        &self.bug
    }

    #[cfg(test)]
    pub(crate) fn made_up(bug: &str) -> Self {
        Self { v: "2.2.8".into(), bug: bug.into(), title: "A bug".into(), pc: String::new(), log: "its last line".into() }
    }
}

/// What the relay is sent: a [`Report`] and the player's words.
#[derive(Serialize)]
struct Body<'a> {
    #[serde(flatten)]
    report: &'a Report,
    #[serde(skip_serializing_if = "str::is_empty")]
    said: &'a str,
    /// The numbers of those sent before (`my_reports::numbers`).
    #[serde(skip_serializing_if = "<[u64]>::is_empty")]
    mine: &'a [u64],
}

/// How it went, for the window to word.
#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Sent {
    /// It arrived: `number` is the player's to find it by, no other report has it. With `key` its launcher, and nobody else, writes
    /// back to our answer (`my_reports::back`).
    Sent {
        number: u64,
        #[serde(skip)]
        key: String,
    },
    /// This player sent several already.
    Many,
    /// The team takes no more from this player: with its words, or none.
    Banned { said: String },
    /// It did not leave: no network, or the relay cannot take it now.
    Failed,
    /// Nothing is sent from a development build.
    Development,
}

// ---------------------------------------------------------------------------
// Which bug
// ---------------------------------------------------------------------------

/// A run that ended badly, for a report on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Crash {
    kind: Kind,
    /// The native engine played.
    native: bool,
    end: Ending,
}

/// What a run's exit code and lines say of its end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ending {
    pub code: Option<i32>,
    /// `panicked at <file>:<line>:<column>:`, and the line after it.
    pub panic: Option<String>,
    pub panic_said: Option<String>,
    /// `unhandled exception <code> at <module>+<offset> …`, and the frames under it.
    pub fault: Option<String>,
    pub frames: Vec<String>,
    /// Why the graphics card was lost (`device_removed.rs`).
    pub removed: Option<String>,
    /// `Error: …`, what leonida.exe says when it gives up by itself.
    pub error: Option<String>,
}

/// Windows' own: an exception raised there (every C++ one is) belongs to whoever called.
const SYSTEM: &[&str] = &[
    "ntdll.dll", "kernel32.dll", "kernelbase.dll", "ucrtbase.dll", "msvcrt.dll", "vcruntime140.dll",
    "vcruntime140_1.dll", "msvcp140.dll", "user32.dll", "win32u.dll",
];

impl Crash {
    /// The end of a run of `kind`; `None` for what is no bug: the NVIDIA profile step, a card that cannot run the game,
    /// and a game of another version.
    pub fn of(kind: Kind, end: Ending) -> Option<Self> {
        let refused = end.code == Some(78) || end.error.as_deref().is_some_and(|error| error.contains(". Nothing was prepared. ("));
        (kind != Kind::Profile && !refused).then_some(Self { kind, native: false, end })
    }

    /// The same, of a game the native engine played.
    pub fn by_native(self, native: bool) -> Self {
        Self { native, ..self }
    }

    /// It crashed in the graphics card's driver while that showed a picture by its Smooth Motion.
    pub fn in_smooth_motion(&self) -> bool {
        self.in_driver().is_some() && device_removed::smooth_motion_among(&self.end.frames)
    }

    /// The driver's shader compiler crashed, at one of the places known for it. (Not while Smooth Motion showed a picture: the driver goes through one of
    /// them then, too.)
    pub fn in_nvidia_compiler(&self) -> bool {
        if self.in_smooth_motion() {
            return false;
        }
        let at = self.end.fault.as_deref().and_then(fault).and_then(|(_, at)| place(at));
        at.is_some_and(|(module, offset)| {
            u64::from_str_radix(&offset, 16).is_ok_and(|offset| device_removed::in_nvidia_compiler(&module, offset))
        })
    }

    /// The part of the graphics card's driver the game's code was in when it crashed (`nvgpucomp64.dll`).
    pub fn in_driver(&self) -> Option<String> {
        let (_, at) = self.end.fault.as_deref().and_then(fault)?;
        place(at).map(|(module, _)| module).filter(|module| device_removed::is_driver(module))
    }

    /// What tells this bug from another, and its title. What the run said is cleaned before a name is made of it: a
    /// name whose digits are gone would no longer be known.
    fn named(&self, private: &Private) -> (String, String) {
        let clean = |said: &Option<String>| said.as_deref().map(|said| private.scrub(said));
        let end = Ending { panic_said: clean(&self.end.panic_said), error: clean(&self.end.error), ..self.end.clone() };
        let (mut bug, mut title) = name(&end);
        if self.kind == Kind::Shaders {
            // This step has ends of its own; a module's place is the same bug in both.
            if !bug.starts_with("crash:") {
                bug.insert_str(0, "prepare-");
            }
            title.insert_str(0, "Preparing shaders: ");
        }
        if self.native {
            // Another program than the usual engine: the same place in it, or in the driver, is another bug.
            bug.insert_str(0, "native-");
            title.insert_str(0, "Native engine: ");
        }
        bug.truncate(MAX_BUG);
        (bug, plain(&private.scrub(&title), MAX_TITLE, false))
    }
}

fn name(end: &Ending) -> (String, String) {
    if let Some(panic) = &end.panic {
        return panicked(panic, end.panic_said.as_deref().unwrap_or(""));
    }
    let code = end.code.map(|code| code as u32);
    if let Some((said, at)) = end.fault.as_deref().and_then(fault) {
        let outside = |at: &str| place(at).filter(|(module, _)| !SYSTEM.contains(&module.as_str()));
        let under = |frame: &String| outside(frame.trim().strip_prefix('#')?.split_once(' ')?.1);
        return match outside(at).or_else(|| end.frames.iter().find_map(under)) {
            Some((module, offset)) => {
                let compiler = u64::from_str_radix(&offset, 16).is_ok_and(|at| device_removed::in_nvidia_compiler(&module, at));
                let of = match compiler || device_removed::is_driver(&module) {
                    true if device_removed::smooth_motion_among(&end.frames) => ", with NVIDIA's Smooth Motion",
                    true if compiler => ", NVIDIA's shader compiler",
                    _ => "",
                };
                (format!("crash:{module}+{offset}"), format!("Crash {said} in {module}+0x{offset}{of}"))
            }
            // Windows' own code ended the program for somebody it does not name (`abort`): the same end as with no place.
            None if code == Some(0xC000_0409) => match place(at) {
                Some((module, offset)) => ("exit:c0000409".to_owned(), format!("Ended with 0xc0000409 in {module}+0x{offset}")),
                None => ("exit:c0000409".to_owned(), "Ended with 0xc0000409".to_owned()),
            },
            // Nowhere with a name: the address changes at every start.
            None => (format!("crash:{}", key(said.trim_start_matches("0x"))), format!("Crash {said}")),
        };
    }
    match code {
        // One bug for each reason: the exit code is the same for all of them.
        Some(code @ (0x887A_0005 | 0x887A_0006 | 0x887A_0007 | 0x887A_0020)) => match &end.removed {
            Some(why) => (format!("gpu:{code:x}:{}", key(why.rsplit("(0x").next().unwrap_or(why))), format!("Graphics device lost: {why}")),
            None => (format!("gpu:{code:x}"), format!("Graphics device lost ({code:#x})")),
        },
        Some(code) if code >= 0x8000_0000 => (format!("exit:{code:x}"), format!("Ended with {code:#x}")),
        code => match end.error.as_deref().map(steady).filter(|said| !said.is_empty()) {
            Some(said) => (format!("error:{}", key(&said)), format!("Error: {said}")),
            None => {
                let code = code.map_or("none".to_owned(), |code| code.to_string());
                (format!("exit:{code}"), format!("Ended with exit code {code}"))
            }
        },
    }
}

/// The code and the place of `unhandled exception 0xc0000005 at <place>`.
fn fault(line: &str) -> Option<(&str, &str)> {
    let at = line.to_ascii_lowercase().find("unhandled exception ")? + "unhandled exception ".len();
    line.get(at..)?.split_once(" at ")
}

/// `<module>+0x<offset>`: both in lower case, the game's own image as `game` (its file's name is a hash).
fn place(text: &str) -> Option<(String, String)> {
    static PLACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*([\w.@-]{1,48})\+0x([0-9a-f]{1,16})\b").unwrap());
    let found = PLACE.captures(text)?;
    let module = found[1].to_ascii_lowercase();
    // (The native engine's game is a program of its own, with the same code at the same places.)
    let module = if module.starts_with("leonida-image-") || module == "leonida-native-game.exe" { "game".to_owned() } else { module.replace('@', "-") };
    Some((module, found[2].to_ascii_lowercase()))
}

/// A Rust panic: the file and the message, without what changes from one PC or version to the next.
fn panicked(at: &str, said: &str) -> (String, String) {
    static PLACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)([\w-]+\.rs):(\d+)").unwrap());
    let place = PLACE.captures(at);
    let file = place.as_ref().map_or("unknown", |found| found.get(1).map_or("unknown", |m| m.as_str()));
    // An old message is on the line itself, after the place.
    let said = steady(said);
    // These say nothing of what went wrong: the line does.
    let bare = ["called `", "index out of bounds", "attempt to ", "explicit panic", "internal error", "not implemented"];
    let line = place.as_ref().map_or("", |found| found.get(2).map_or("", |m| m.as_str()));
    let line = if said.is_empty() || bare.iter().any(|start| said.starts_with(start)) { line } else { "" };
    let bug = [file, line, &said].iter().map(|part| key(part)).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(":");
    let title = if said.is_empty() { format!("Panic in {file}:{line}") } else { format!("Panic in {file}: {said}") };
    (format!("panic:{bug}"), title)
}

/// A message without its numbers, its paths and what it quotes: the same on every PC.
fn steady(said: &str) -> String {
    static CHANGES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r#""[^"]*"?|(?i:\b[a-z]:[\\/][^"<>|*?:\r\n\t]*)|[\w.-]*[\\/][\w.\\/-]+|\b0x[0-9a-fA-F]+|\b[0-9a-fA-F]{8,}\b"#,
            r"|\b\d[\w.,]*"
        ))
        .unwrap()
    });
    let said = said.trim();
    let said = said.strip_prefix("Error:").unwrap_or(said);
    let said = CHANGES.replace_all(said, "_");
    said.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `text` as a part of [`Report::bug`], which the relay takes in `a-z 0-9 _ . : + -` only.
fn key(text: &str) -> String {
    let mut key = String::new();
    for c in text.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_') {
            key.push(c);
        } else if !key.ends_with('-') {
            key.push('-');
        }
    }
    key.trim_matches(['-', '.', '_']).to_owned()
}

// ---------------------------------------------------------------------------
// What it says
// ---------------------------------------------------------------------------

/// The report on `crash`, or on nothing in particular (the player reports a bug): the log is that of the last game, or of the
/// shaders made for it where that came last (a PC can stand still over those, and the player reports it by hand).
pub fn prepare(config: &Config, base: &Path, diagnostic: bool, crash: Option<&Crash>) -> Report {
    let values = settings::load(&config.paths.data_dir).unwrap_or_default();
    let cpu = pcsetup::reg_value(r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString");
    let pc = pc_text(&diagnostics::pc_facts(), cpu.as_deref(), config, &values, diagnostic);
    let kinds = crash.map_or_else(|| vec![Kind::Play, Kind::Shaders], |crash| vec![crash.kind]);
    build(updater::CURRENT_VERSION, crash, &pc, &last_run(config, base, &kinds), &Private::of(config, base))
}

/// The last run of one of `kinds`, with what the native engine's own log and the mods' say of it.
fn last_run(config: &Config, base: &Path, kinds: &[Kind]) -> Run {
    let log = fs::File::open(base.join("logs").join("launcher.log")).and_then(|log| Run::last(BufReader::new(log), kinds, MAX_LOG));
    let mut log = log.unwrap_or_default();
    log.hears(MAX_LOG, |began| native_engine::log_since(config, began));
    log.hears_of_mods(MAX_LOG, |began| slow_mods::lines(&config.paths.leonida_exe, began));
    log
}

fn build(version: &str, crash: Option<&Crash>, pc: &str, log: &Run, private: &Private) -> Report {
    let (bug, title) =
        crash.map_or_else(|| (BY_HAND.to_owned(), "Sent by a player".to_owned()), |crash| crash.named(private));
    let mut report = Report {
        v: version.to_owned(),
        bug,
        title,
        pc: plain(&private.scrub(pc), MAX_PC, true),
        log: String::new(),
    };
    let clean = |text: &str| -> String {
        private.scrub(text).chars().filter(|&c| !c.is_control() || matches!(c, '\n' | '\t')).collect()
    };
    let others = escaped(&serde_json::to_string(&report).unwrap_or_default());
    report.log = log.text(clean, MAX_LOG, MAX_REPORT.saturating_sub(others + ROOM));
    report
}

/// The PC, what PLAY passes the game and what the player changed, in a few lines.
fn pc_text(pc: &PcFacts, cpu: Option<&str>, config: &Config, values: &Values, diagnostic: bool) -> String {
    let info = diagnostics::info_text("", pc, config, values, &[], diagnostic);
    let said = ["Mandy launcher info", "Launcher:", "Game folder found:", "leonida.exe found: yes"];
    let mut lines: Vec<String> =
        info.lines().filter(|line| !said.iter().any(|said| line.starts_with(said))).map(str::to_owned).collect();
    if let Some(cpu) = cpu.map(str::trim).filter(|cpu| !cpu.is_empty()) {
        lines.insert(lines.len().min(3), format!("CPU: {cpu}"));
    }
    let told = [
        "upscaler", "upscaler_mode", "frame_generation", "resolution", "texture_detail", "picture_preset",
        settings::NEURAL_RENDERING,
    ];
    let changed: Vec<String> = values
        .iter()
        .filter(|(key, value)| *value != settings::DEFAULT && !told.contains(&key.as_str()))
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    if !changed.is_empty() {
        lines.push(format!("Changed: {}", changed.join(", ")));
    }
    lines.join("\n")
}

/// The UTF-16 units of `json`, which is written already.
fn escaped(json: &str) -> usize {
    json.encode_utf16().count()
}

/// `text` as the relay writes it on Discord (`plain` in reports.js): no control character, and no way out of a block.
pub(crate) fn plain(text: &str, most: usize, lines: bool) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let kept: String = text
        .chars()
        .map(|c| match c {
            '\n' if lines => '\n',
            '`' => '\'',
            c if c.is_control() => ' ',
            '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}' => ' ',
            c => c,
        })
        .collect();
    let kept = kept.trim();
    if kept.encode_utf16().count() <= most {
        return kept.to_owned();
    }
    let mut units = 0;
    let start: String = kept
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units < most
        })
        .collect();
    format!("{start}…")
}

// ---------------------------------------------------------------------------
// Sending it, or keeping it
// ---------------------------------------------------------------------------

/// This launcher has somewhere to send a report to: the window offers it.
pub fn can_send() -> bool {
    address_book::relay(PATH).is_some()
}

/// Sends `report` with what the player wrote. Called for a press of Send, and by nothing else.
pub fn send(report: &Report, said: &str, base: &Path) -> Sent {
    if !live_count::released() {
        return Sent::Development;
    }
    let sent = address_book::relay(PATH).context("this launcher was built without a relay").and_then(|relay| post(&relay, report, said, &my_reports::numbers(base), TIMEOUT));
    sent.unwrap_or_else(|error| {
        updater::log_line(base, &format!("The bug report did not leave: {error:#}"));
        Sent::Failed
    })
}

/// The team's words in the relay's answer to a player who may send no more; empty: it has none.
pub(crate) fn banned(answer: reqwest::blocking::Response) -> String {
    #[derive(Deserialize)]
    struct Words {
        #[serde(default)]
        said: String,
    }
    let mut bytes = Vec::new();
    let read = answer.take(MAX_BANNED).read_to_end(&mut bytes);
    read.ok().and_then(|_| serde_json::from_slice::<Words>(&bytes).ok()).map_or_else(String::new, |words| plain(&words.said, 300, true))
}

fn post(relay: &str, report: &Report, said: &str, mine: &[u64], timeout: Duration) -> Result<Sent> {
    // The tests have a relay of their own: none of them writes to the team.
    #[cfg(test)]
    ensure!(relay.starts_with("http://127.0.0.1:"), "a test reached for {relay}");
    let said = plain(said, MAX_SAID, true);
    let answer = Client::builder()
        .connect_timeout(timeout)
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(updater::user_agent())
        .build()?
        .post(relay)
        .header("Content-Type", "application/json")
        .body(serde_json::to_vec(&Body { report, said: &said, mine })?)
        .send()?;
    match answer.status().as_u16() {
        200 => {}
        403 => return Ok(Sent::Banned { said: banned(answer) }),
        429 => return Ok(Sent::Many),
        status => bail!("HTTP {status}"),
    }
    #[derive(Deserialize)]
    struct Answer {
        number: u64,
        #[serde(default)]
        key: String,
    }
    let mut bytes = Vec::new();
    answer.take(MAX_ANSWER + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_ANSWER, "too long an answer");
    let Answer { number, key } = serde_json::from_slice(&bytes)?;
    Ok(Sent::Sent { number, key })
}

/// The report as a text file in the logs folder, for a player whose report did not leave.
pub fn save(report: &Report, said: &str, base: &Path, now: u64) -> Result<PathBuf> {
    let logs = base.join("logs");
    fs::create_dir_all(&logs)?;
    let path = logs.join(format!("mandy-report-{now}.txt"));
    fs::write(&path, text(report, &plain(said, MAX_SAID, true)))
        .with_context(|| format!("Writing {}", path.display()))?;
    Ok(path)
}

/// The report to read: each field under its name, as the window shows it (`reportText` in src/lib/state/report.ts).
fn text(report: &Report, said: &str) -> String {
    let fields = [
        ("v", report.v.as_str()),
        ("bug", &report.bug),
        ("title", &report.title),
        ("said", said),
        ("pc", &report.pc),
        ("log", &report.log),
    ];
    let fields = fields.iter().filter(|(_, text)| !text.is_empty());
    fields.map(|(name, text)| format!("{name}:{}{text}\n", if text.contains('\n') { "\n" } else { " " })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use live_count::fake::{ok, relay};

    fn frames(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|&line| line.to_owned()).collect()
    }

    fn crash(end: Ending) -> (String, String) {
        let (bug, title) = Crash::of(Kind::Play, end).unwrap().named(&nobody());
        // What the relay takes (`KEY` in reports.js).
        assert!(Regex::new("^[a-z0-9][a-z0-9_.:+-]{2,79}$").unwrap().is_match(&bug), "{bug}");
        (bug, title)
    }

    fn named(bug: &str, title: &str) -> (String, String) {
        (bug.to_owned(), title.to_owned())
    }

    #[test]
    fn a_crash_in_the_cards_driver_names_the_part_it_was_in() {
        let part = |fault: &str| {
            let end = Ending { code: Some(0xC000_0005_u32 as i32), fault: Some(fault.into()), ..Ending::default() };
            Crash::of(Kind::Play, end).unwrap().in_driver()
        };
        assert_eq!(part("unhandled exception 0xc0000005 at nvgpucomp64.dll+0x1A2b (read 0x0)").as_deref(), Some("nvgpucomp64.dll"));
        for driver in ["NVWGF2UMX.DLL", "amdxc64.dll", "amdxx64.dll", "igd12umd64.dll", "igc64.dll"] {
            assert_eq!(part(&format!("unhandled exception 0xc0000005 at {driver}+0x10")), Some(driver.to_ascii_lowercase()));
        }
        for other in ["ntdll.dll+0x10", "sl.interposer.dll+0x10", "nvngx_dlss.dll+0x10", "leonida-image-abc.dll+0x10", "leonida-native-game.exe+0x10", "0x1055ed49 (execute)"] {
            assert_eq!(part(&format!("unhandled exception 0xc0000005 at {other}")), None, "{other}");
        }
    }

    #[test]
    fn a_crash_is_named_by_its_module_and_offset() {
        let at = |fault: &str| crash(Ending { code: Some(0xC000_0005_u32 as i32), fault: Some(fault.into()), ..Ending::default() });
        assert_eq!(
            at("unhandled exception 0xc0000005 at nvwgf2umx.dll+0x1A2b (read 0x7ff612345678: nothing mapped there)"),
            named("crash:nvwgf2umx.dll+1a2b", "Crash 0xc0000005 in nvwgf2umx.dll+0x1a2b")
        );
        // The game's image has a hash for a name, and the line may begin with a capital.
        assert_eq!(
            at("Leonida: unhandled exception 0x80000003 at leonida-image-b99f876b74d4a77f.dll+0x2279daa"),
            named("crash:game+2279daa", "Crash 0x80000003 in game+0x2279daa")
        );
    }

    #[test]
    fn a_crash_with_smooth_motion_at_work_is_not_the_drivers_compilers() {
        let at = |place: &str, calls: &[&str]| {
            let frames = calls.iter().enumerate().map(|(n, call)| format!("#{n}  {call}")).collect();
            let end = Ending { fault: Some(format!("unhandled exception 0xc0000005 at {place} (read 0x1ab)")), frames, ..Ending::default() };
            (name(&end), Crash::of(Kind::Play, end).unwrap())
        };
        let (place, shown) = ("nvwgf2umx.dll+0xb1722c", ["nvwgf2umx.dll+0xb1722c", "dxgi.dll+0x4f7a", "NvPresent64.dll+0x4a944"]);
        let ((bug, title), crash) = at(place, &shown);
        assert_eq!((bug.as_str(), crash.in_smooth_motion(), crash.in_nvidia_compiler()), ("crash:nvwgf2umx.dll+b1722c", true, false));
        assert_eq!(title, "Crash 0xc0000005 in nvwgf2umx.dll+0xb1722c, with NVIDIA's Smooth Motion");
        let ((same, title), crash) = at(place, &shown[..2]);
        assert_eq!((same, crash.in_smooth_motion(), crash.in_nvidia_compiler()), (bug, false, true));
        assert!(title.ends_with(", NVIDIA's shader compiler"), "{title}");
        // A crash of the game's own, with it loaded: nothing of the driver's.
        assert!(!at("leonida-native-game.exe+0x18908e", &shown).1.in_smooth_motion());
    }

    #[test]
    fn an_exception_raised_by_windows_belongs_to_its_caller() {
        let thrown = "unhandled exception 0xe06d7363 at KERNELBASE.dll+0x12345 (C++ std::bad_alloc thrown)";
        let calls = frames(&["#0  KERNELBASE.dll+0x12345", "#1  VCRUNTIME140.dll+0x66", "#2  sl.dlss_g.dll+0xabc", "#3  ntdll.dll+0x1"]);
        let end = Ending { fault: Some(thrown.into()), frames: calls.clone(), ..Ending::default() };
        assert_eq!(crash(end), named("crash:sl.dlss_g.dll+abc", "Crash 0xe06d7363 in sl.dlss_g.dll+0xabc"));
        // Nothing with a name: a bare address changes at every start.
        let end = Ending { fault: Some("unhandled exception 0xc0000005 at 0x1055ed49 (execute)".into()), frames: calls[..2].to_vec(), ..Ending::default() };
        assert_eq!(crash(end), named("crash:c0000005", "Crash 0xc0000005"));
    }

    #[test]
    fn a_panic_is_named_by_its_file_and_message_without_what_changes() {
        let at = |panic: &str, said: &str| {
            crash(Ending { code: Some(101), panic: Some(panic.into()), panic_said: Some(said.into()), ..Ending::default() })
        };
        let one = at(r"panicked at crates\leonida-gpu\src\host.rs:1204:9:", r#"no heap of 4096 bytes for "C:\Users\Jane\x" at 0x7ff6123"#);
        assert_eq!(one, named("panic:host.rs:no-heap-of-_-bytes-for-_-at", "Panic in host.rs: no heap of _ bytes for _ at _"));
        assert_eq!(one.0, at("panicked at src/host.rs:1310:9:", r#"no heap of 8 bytes for "D:\y" at 0x1"#).0);
        // Rust's own words say nothing: the line does.
        assert_eq!(
            at("panicked at /rustc/48a2/library/x.rs:7:5:", "called `Option::unwrap()` on a `None` value"),
            named("panic:x.rs:7:called-option-unwrap-on-a-none-value", "Panic in x.rs: called 'Option::unwrap()' on a 'None' value")
        );
        assert_eq!(at("panicked at src/a.rs:12:1:", ""), named("panic:a.rs:12", "Panic in a.rs:12"));
        let long = "word ".repeat(60);
        assert_eq!(at("panicked at src/a.rs:12:1:", &long).0.len(), MAX_BUG);
    }

    #[test]
    fn an_end_without_a_place_is_named_by_its_code_or_its_error() {
        let code = |code: u32| crash(Ending { code: Some(code as i32), ..Ending::default() });
        assert_eq!(code(0x887A_0005), named("gpu:887a0005", "Graphics device lost (0x887a0005)"));
        let why = Some("DXGI_ERROR_DEVICE_HUNG (0x887A0006)".to_owned());
        let hung = crash(Ending { code: Some(0x887A_0005_u32 as i32), removed: why, ..Ending::default() });
        assert_eq!(hung, named("gpu:887a0005:887a0006", "Graphics device lost: DXGI_ERROR_DEVICE_HUNG (0x887A0006)"));
        assert_eq!(code(0xC000_0409), named("exit:c0000409", "Ended with 0xc0000409"));
        // With the place Windows wrote down: a library's or a driver's is the bug, its own is told and keeps the name.
        let at = |place: &str| {
            let fault = Some(format!("unhandled exception 0xc0000409 at {place} (read in Windows' own log)"));
            crash(Ending { code: Some(0xC000_0409_u32 as i32), fault, ..Ending::default() })
        };
        assert_eq!(at("sl.dlss_g.dll+0x4a2f0"), named("crash:sl.dlss_g.dll+4a2f0", "Crash 0xc0000409 in sl.dlss_g.dll+0x4a2f0"));
        assert_eq!(at("ucrtbase.dll+0x7286e"), named("exit:c0000409", "Ended with 0xc0000409 in ucrtbase.dll+0x7286e"));
        assert_eq!(code(3), named("exit:3", "Ended with exit code 3"));
        assert_eq!(crash(Ending::default()), named("exit:none", "Ended with exit code none"));
        let error = Ending { code: Some(1), error: Some(r"Error: opening D:\Games\x.rpf: 3 of 5".into()), ..Ending::default() };
        assert_eq!(crash(error), named("error:opening-folder-_-_-of", "Error: opening <folder>_: _ of _"));
    }

    #[test]
    fn some_ends_are_no_bug_and_the_shader_step_has_its_own() {
        assert_eq!(Crash::of(Kind::Play, Ending { code: Some(78), ..Ending::default() }), None);
        let other = "Error: the game in this folder is version 1.0.3.0. Nothing was prepared. (LEONIDA_ANY_BUILD=1 goes on all the same.)";
        assert_eq!(Crash::of(Kind::Play, Ending { code: Some(1), error: Some(other.into()), ..Ending::default() }), None);
        assert_eq!(Crash::of(Kind::Profile, Ending { code: Some(2), ..Ending::default() }), None);
        let step = Crash::of(Kind::Shaders, Ending { code: Some(3), ..Ending::default() }).unwrap();
        assert_eq!(step.named(&nobody()), named("prepare-exit:3", "Preparing shaders: Ended with exit code 3"));
    }

    /// Nobody's PC: nothing but the rules that need no name.
    fn nobody() -> Private {
        Private::of(&Config::default(), Path::new(""))
    }

    fn run(log: &str) -> Run {
        Run::last(log.as_bytes(), &[Kind::Play], MAX_LOG).unwrap()
    }

    fn report(log: &str) -> Report {
        build("2.2.0", None, "GPU: a card", &run(log), &nobody())
    }

    #[test]
    fn a_long_log_keeps_both_ends_within_the_relays_limits() {
        // Quotes and backslashes take two characters each once written.
        for line in ["plain line of the log\n", "\"\\\"\\\"\\ \\\"\\\"\\\"\n", "é😀 \u{1b}[0m\n"] {
            // (Lines that differ by their words: like ones are counted, not kept.)
            let lines: String = (0..800_000 / line.len()).map(|n| format!("{}{line}", ["a ", "b ", "c "][n % 3])).collect();
            let report = report(&format!("first\n{lines}last"));
            assert!(report.log.starts_with("first\na ") && report.log.ends_with("last"), "{line}");
            assert_eq!(report.log.matches(" lines left out]\n").count(), 1);
            assert!(!report.log.contains('\u{1b}'));
            let units = report.log.encode_utf16().count();
            assert!(units <= MAX_LOG, "{units}");
            let worst = "\\".repeat(MAX_SAID);
            let body = serde_json::to_string(&Body { report: &report, said: &worst, mine: &[1_234_567; 20] }).unwrap();
            let whole = escaped(&body);
            assert!(whole <= MAX_REPORT, "{whole}");
            // And as much as there is room for: one of the two limits is near.
            assert!(units > MAX_LOG - 100 || whole > MAX_REPORT - 400, "{units} {whole}");
        }
        assert_eq!(report("short\n").log, "short");
    }

    #[test]
    fn the_pc_is_a_few_lines_and_what_the_player_changed() {
        let mut config = Config::default();
        config.launch.console = "series-x".into();
        let pc = PcFacts {
            os: "Windows 11 (25H2)".into(),
            gpu: "NVIDIA GeForce RTX 4070".into(),
            vram_gb: 11.7,
            driver: Some("621.40".into()),
            ram_gb: 31.8,
            memory: Vec::new(),
        };
        let values: Values = [("upscaler", "dlss"), ("sharpness", "0.4"), ("crowd", "default"), ("vsync", "off")]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect();
        let text = pc_text(&pc, Some(" Intel(R) Core(TM) Ultra 7 "), &config, &values, false);
        assert_eq!(
            text.lines().collect::<Vec<_>>(),
            [
                "System: Windows 11 (25H2)",
                "GPU: NVIDIA GeForce RTX 4070, 12 GB VRAM, driver 621.40",
                "RAM: 32 GB",
                "CPU: Intel(R) Core(TM) Ultra 7",
                "Profile: Series X",
                "Upscaler: dlss",
                "Frame generation: default",
                "Resolution: default",
                "Texture detail: default",
                "leonida.exe found: no",
                "Changed: sharpness=0.4, vsync=off",
            ]
        );
        assert!(text.encode_utf16().count() < MAX_PC / 2);
        assert_eq!(plain(&"é`\u{7}\n".repeat(400), MAX_PC, true).encode_utf16().count(), MAX_PC);
        assert_eq!(plain(" a`b\r\nc\u{202e}d ", 40, false), "a'b c d");
    }

    #[test]
    fn nothing_of_the_player_is_left_in_any_field() {
        let private = "at 192.168.1.20, token=abc, room K7M-9P2, C:\\Users\\Jane\\x.log";
        let end = Ending { code: Some(1), error: Some(format!("Error: {private}")), ..Ending::default() };
        let crash = Crash::of(Kind::Play, end).unwrap();
        let report = build("2.2.0", Some(&crash), private, &run(&format!("{private}\n  code 48 8b 01\n")), &nobody());
        let clean = "at <address>, token=<removed>, room <invite>, <folder>\\x.log";
        assert_eq!(report.pc, clean);
        assert_eq!(report.title, "Error: at <address>, token=<removed>, room <invite>, <folder>_");
        assert_eq!(report.bug, "error:at-address-token-removed-room-invite-folder");
        assert_eq!(report.log, format!("{clean}\n[game data left out]"));
    }

    /// The plugin a mod's log calls slow is in the report of that game, cleaned as all of it is, and nothing else of that log is; what the
    /// game said last stands right before it.
    #[test]
    fn what_a_mods_log_says_of_slowness_is_in_the_report_cleaned() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        let mut config = Config::default();
        config.paths.leonida_exe = dir.path().join("bin").join("leonida.exe");
        let log_with = |config: &Config, kinds: &[Kind]| build("2.2.8", None, "", &last_run(config, dir.path(), kinds), &nobody()).log;
        let game = "[launcher] Play • leonida.exe\n[stderr] 2026-12-28T17:35:47.850154Z  INFO a: the game begins\n[stdout] the last words\n";
        write("logs/launcher.log", game);
        let without = log_with(&config, &[Kind::Play]);
        assert!(without.ends_with("the game begins\n[stdout] the last words"), "{without}");
        write(
            "mods/ViceHook.log",
            "[16:57:05.000] Jane said hello from C:\\Users\\Jane\\x\n\
             [16:57:06.755] plugin C:\\Users\\Jane Doe\\mods\\Fast.asi takes 5.2 ms a frame (over 5 ms): the game may stutter (console: perf)\n\
             [16:57:07.001] plugin for 192.168.1.20.asi takes 9.9 ms a frame (over 5 ms): the game may stutter (console: perf)\n",
        );
        write("mods/vise/vise.log", "[WARN] perf hitch: severe 92123us top vise-luau 90000us, VImenu 2100us\n[INFO] room K7M-9P2\n");
        let said = "ViceHook.log 16:57:07.001 (local time): plugin for <address>.asi takes 9.9 ms a frame (over 5 ms): the game may stutter (console: perf)\n\
                    vise.log: perf hitch: severe 92123us top vise-luau 90000us, VImenu 2100us";
        assert_eq!(log_with(&config, &[Kind::Play]), format!("{without}\n{said}"));
        // ViceHook says it once, early, and the game goes on for long after that.
        let later = "[stderr] 2099-12-28T17:35:47.850154Z  INFO a: long after that\n";
        write("logs/launcher.log", &format!("{game}{later}"));
        assert!(log_with(&config, &[Kind::Play]).ends_with(said));
        // A run nobody knows the time of, and one that came after that game.
        write("logs/launcher.log", "[launcher] Play • leonida.exe\n[stdout] no time\n");
        assert!(!log_with(&config, &[Kind::Play]).contains("perf hitch"));
        write("logs/launcher.log", &format!("{game}[launcher] Play • leonida.exe\n{later}"));
        assert!(!log_with(&config, &[Kind::Play]).contains("perf hitch"));
    }

    /// A native game's crash is in its report with where it was, what it read, its registers and its calls, and with nothing
    /// else of the file they are from.
    #[test]
    fn a_native_crash_is_in_the_report_with_its_registers_and_calls() {
        const RAX: &str = "rax 0x10 rbx 0x7ff612345678 rcx 0x7ff612345678 rdx 0x7ff612345678 rsi 0x1f0 rdi 0x1f1 rsp 0xd3f5aff0 rbp 0x0";
        const R8: &str = "r8 0x0 r9 0x1 r10 0x2 r11 0x246 r12 0x0 r13 0x0 r14 0x3 r15 0xffffffffffffffff";
        let calls: String = (0..40).map(|n| format!("  #{n:<2} leonida-native-game.exe+{:#x}\n", 0x96_79b9 + 0x100 * n)).collect();
        let written = format!(
            "unix time 7, process 3\nmandy: unhandled exception 0xc0000005 at leonida-native-game.exe+0x9679b9 (read 0x2c: nothing mapped there)\n  {RAX}\n  {R8}\n\
             {calls}  at rbx: 0x6d6f6d 0x7463 [C:\\Users\\Jane Doe\\a.dll+0x9] - (the player's car)\n  title said: the last words\n\n"
        );
        let crash = native_engine::crashes_in(&written).remove(0);
        let log: String = crash.told().map(|line| format!("[native] {line}\n")).collect();
        let report = build("2.2.6", None, "", &run(&format!("{}{log}", "[native] a line of before\n".repeat(3000))), &nobody());
        assert!(report.log.contains("[native] unhandled exception 0xc0000005 at leonida-native-game.exe+0x9679b9 (read 0x2c: nothing mapped there)\n"));
        let whole: String = calls.lines().map(|call| format!("[native] {}\n", call.trim())).collect();
        assert!(report.log.ends_with(format!("(read 0x2c: nothing mapped there)\n[native] {RAX}\n[native] {R8}\n{whole}").trim_end()), "{}", report.log);
        assert_eq!(crash.told().count(), 43);
        for left in ["at rbx", "0x6d6f6d", "Jane", "car", "last words", "unix time", "process 3"] {
            assert!(!report.log.contains(left), "{left}");
        }
    }

    fn sent(report: &Report, said: &str, answer: &str) -> (Result<Sent>, serde_json::Value) {
        let (address, server) = relay("/v1/report", &[answer]);
        let sent = post(address, report, said, &[], TIMEOUT);
        let asked = server.join().unwrap().remove(0);
        let (head, body) = asked.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("POST /v1/report HTTP/1.1\r\n"), "{head}");
        assert!(head.to_ascii_lowercase().contains("content-type: application/json"), "{head}");
        (sent, serde_json::from_str(body).unwrap())
    }

    #[test]
    fn what_is_sent_is_what_is_shown() {
        let report = report("the end\nof \"the\" log\n");
        let (answer, body) = sent(&report, " I drove `fast`\nat night ", &ok(r#"{"number":3,"key":"abc"}"#));
        assert_eq!(answer.unwrap(), Sent::Sent { number: 3, key: "abc".into() });
        let shown = serde_json::to_value(&report).unwrap();
        let mut want = shown.clone();
        want["said"] = "I drove 'fast'\nat night".into();
        assert_eq!(body, want);
        // Nothing written: the field is not there, and nothing else is.
        let (_, body) = sent(&report, "  ", &ok(r#"{"number":4}"#));
        assert_eq!(body, shown);
        let fields: Vec<&String> = body.as_object().unwrap().keys().collect();
        assert_eq!(fields, ["bug", "log", "pc", "title", "v"]);
    }

    #[test]
    fn an_answer_is_a_number_several_already_or_a_failure() {
        let report = report("x");
        let answer = |answer: &str| sent(&report, "", answer).0;
        let status = |status: &str| format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        assert_eq!(answer(&status("429 Too Many Requests")).unwrap(), Sent::Many);
        for refused in ["503 Service Unavailable", "400 Bad Request", "413 Too Large", "307 Moved"] {
            assert!(answer(&status(refused)).unwrap_err().to_string().starts_with("HTTP "), "{refused}");
        }
        for odd in ["", "<html>", r#"{"number":-1}"#, r#"{"n":1}"#, &format!(r#"{{"number":1,"x":"{}"}}"#, "x".repeat(300))] {
            assert!(answer(&ok(odd)).is_err(), "{odd}");
        }
        // Nobody there, and somebody who never answers.
        assert!(post("http://127.0.0.1:9/v1/report", &report, "", &[], TIMEOUT).is_err());
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/v1/report", silent.local_addr().unwrap());
        assert!(post(&address, &report, "", &[], Duration::from_millis(200)).is_err());
    }

    #[test]
    fn no_test_and_no_development_build_reaches_the_teams_relay() {
        const RELAY: &str = "https://relay.example/v1/report";
        #[cfg(not(feature = "real-places"))]
        assert_eq!(address_book::relay(PATH).as_deref(), Some(RELAY));
        let base = tempfile::tempdir().unwrap();
        // As the window calls it.
        assert_eq!(send(&report("x"), "", base.path()), Sent::Development);
        assert!(!base.path().join("logs").exists(), "it was not even tried");
        let error = post(RELAY, &report("x"), "", &[], TIMEOUT).unwrap_err();
        assert!(error.to_string().starts_with("a test reached for"), "{error}");
    }

    #[test]
    fn a_report_that_did_not_leave_can_be_kept() {
        let base = tempfile::tempdir().unwrap();
        let path = save(&report("one\ntwo"), "driving", base.path(), 5).unwrap();
        assert_eq!(path, base.path().join("logs").join("mandy-report-5.txt"));
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "v: 2.2.0\nbug: manual\ntitle: Sent by a player\nsaid: driving\npc: GPU: a card\nlog:\none\ntwo\n"
        );
    }

    /// `prepare` on a real log, to read what it leaves: `MANDY_LOG` names the log, `MANDY_LOG_OUT` where the report goes.
    #[test]
    #[ignore = "reads the log of a game"]
    fn report_of_a_log() {
        let base = tempfile::tempdir().unwrap();
        fs::create_dir_all(base.path().join("logs")).unwrap();
        fs::copy(std::env::var("MANDY_LOG").unwrap(), base.path().join("logs").join("launcher.log")).unwrap();
        let report = prepare(&Config::default(), base.path(), false, None);
        fs::write(std::env::var("MANDY_LOG_OUT").unwrap(), text(&report, "")).unwrap();
    }
}
