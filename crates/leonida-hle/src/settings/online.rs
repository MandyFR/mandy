//! F1's Online tab (`crate::online`): its rows, what Enter does on each, the text typed on one,
//! and `online.ini` beside `settings.ini` (the name, the port of a direct session, and whether a
//! port may be opened on the router).

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use leonida_core::i18n::{format, text as t};

use leonida_menu::settings::{Control, Tone};

use super::State;
use super::menu::{BACK, CONFIRM, TOGGLE};
use crate::online::{self, Ask, NAME_MAX, SAY_MAX};

pub(super) const TAB: &str = "online.tab";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Row {
    /// The session in one line; Enter does nothing.
    Status,
    Name,
    /// Hosts with a room code.
    HostCode,
    /// Whether hosting may open a port on the router (UPnP, NAT-PMP); off until the player says so.
    OpenPort,
    /// Hosts by this PC's address.
    HostDirect,
    Join,
    /// The code (or address) to the clipboard.
    Copy,
    Say,
    Leave,
    /// Another player, by the place in the list.
    Player(usize),
}

/// The tab's sections now; none with `LEONIDA_ONLINE=0`, and the tab is not there.
pub(super) fn sections() -> Vec<(&'static str, Vec<Row>)> {
    if !online::enabled() {
        return Vec::new();
    }
    rows(
        online::active(),
        online::connecting(),
        online::invite().is_some(),
        online::players().len(),
    )
}

fn rows(on: bool, connecting: bool, invite: bool, players: usize) -> Vec<(&'static str, Vec<Row>)> {
    if connecting {
        return vec![("online.section.session", vec![Row::Status, Row::Leave])];
    }
    if !on {
        return vec![(
            "online.section.play",
            vec![
                Row::Status,
                Row::Name,
                Row::HostCode,
                Row::OpenPort,
                Row::HostDirect,
                Row::Join,
            ],
        )];
    }
    let mut session = vec![Row::Status];
    session.extend(invite.then_some(Row::Copy));
    session.extend([Row::Say, Row::Leave]);
    vec![
        ("online.section.session", session),
        (
            "online.section.players",
            (0..players).map(Row::Player).collect(),
        ),
    ]
}

/// The row's texts in the locales are `online.<this>.label` and `.about`.
fn key(row: Row) -> &'static str {
    match row {
        Row::Status => "status",
        Row::Name => "name",
        Row::HostCode => "host_code",
        Row::OpenPort => "open_port",
        Row::HostDirect => "host_direct",
        Row::Join => "join",
        Row::Copy => "copy",
        Row::Say => "say",
        Row::Leave => "leave",
        Row::Player(_) => "player",
    }
}

/// The row's name; another player's is theirs.
pub(super) fn label(row: Row) -> String {
    match row {
        Row::Player(i) => online::players().into_iter().nth(i).map(|p| p.name).unwrap_or_default(),
        _ => t(&format!("online.{}.label", key(row))).to_owned(),
    }
}

/// The text typed on `row`, while one is.
fn being_typed(row: Row) -> Option<String> {
    lock(&TYPING).as_ref().filter(|typed| typed.row == row).map(|typed| format!("{}_", typed.text))
}

/// What stands at the right of a row: what it says, or what its button does.
pub(super) fn shown(settings: &Path, row: Row) -> String {
    if let Some(text) = being_typed(row) {
        return text;
    }
    match row {
        Row::Status => online::status(),
        Row::Name => config(settings).name,
        Row::Copy => t("online.do.copy").to_owned(),
        Row::HostCode | Row::HostDirect => t("online.do.host").to_owned(),
        Row::Join => t("online.do.join").to_owned(),
        Row::Say => t("online.do.write").to_owned(),
        Row::Leave => t("online.do.leave").to_owned(),
        Row::OpenPort => String::new(),
        Row::Player(i) => match online::players().into_iter().nth(i) {
            Some(p) if p.in_vehicle => t("online.player.vehicle").to_owned(),
            Some(_) => t("online.player.foot").to_owned(),
            None => String::new(),
        },
    }
}

pub(super) fn control(row: Row) -> Control {
    match row {
        Row::Status | Row::Player(_) => Control::Info,
        Row::Name => Control::Text,
        Row::OpenPort => Control::Switch,
        _ if being_typed(row).is_some() => Control::Text,
        _ => Control::Button,
    }
}

pub(super) fn about(settings: &Path, row: Row) -> String {
    match row {
        Row::HostDirect => format("online.host_direct.about", &[&config(settings).port]),
        _ => t(&format!("online.{}.about", key(row))).to_owned(),
    }
}

/// What the card beside the list says under a row's help: what a connection shows of the player
/// and does with the save (before one), then the last thing that happened and the chat.
pub(super) fn notes(row: Row) -> Vec<(String, Tone)> {
    let mut out = Vec::new();
    // Before any session: what playing online shows of the player, said plainly.
    if !online::active() && !online::connecting() {
        out.push((t("online.warning").to_owned(), Tone::Warn));
    }
    let shows = match row {
        Row::HostCode => Some("online.shows.code"),
        Row::HostDirect => Some("online.shows.direct"),
        Row::Join => Some("online.shows.join"),
        _ => None,
    };
    if let Some(shows) = shows {
        out.push((t(shows).to_owned(), Tone::Info));
        out.push((t("online.save").to_owned(), Tone::Info));
    }
    let note = online::note();
    if !note.is_empty() {
        out.push((note, Tone::Info));
    }
    out.extend(online::chat().into_iter().map(|said| (said.replace('\t', " "), Tone::Info)));
    out
}

/// Whether hosting may open a port on the router.
pub(super) fn open_port(settings: &Path) -> bool {
    config(settings).open_port
}

pub(super) fn set_open_port(s: &mut State, open_port: bool) {
    let to = Config { open_port, ..config(&s.path) };
    s.menu.note = set_config(&s.path, to).err().map(|e| e.to_string());
}

/// The row whose warning was shown, and when: a second Enter runs it. Then those agreed to in
/// this run.
#[derive(Default)]
struct Asked {
    row: Option<(Row, Instant)>,
    agreed: Vec<Row>,
}

static ASKED: Mutex<Asked> = Mutex::new(Asked {
    row: None,
    agreed: Vec::new(),
});

/// The least time between the two: a double click is not the player's yes to a text.
const READ: Duration = Duration::from_millis(700);

impl Asked {
    /// Whether `row` may connect: at once when agreed to before, else at the second Enter on it.
    fn yes(&mut self, row: Row, now: Instant) -> bool {
        if self.agreed.contains(&row) {
            return true;
        }
        match self.row {
            Some((asked, at)) if asked == row => {
                let read = now.saturating_duration_since(at) >= READ;
                if read {
                    self.row = None;
                    self.agreed.push(row);
                }
                read
            }
            _ => {
                self.row = Some((row, now));
                false
            }
        }
    }
}

/// Enter on a row.
pub(super) fn run(s: &mut State, row: Row) {
    let c = config(&s.path);
    if !matches!(row, Row::HostCode | Row::HostDirect) {
        lock(&ASKED).row = None;
    }
    s.menu.note = match row {
        Row::Status | Row::Player(_) => None,
        Row::Name => type_on(row, c.name),
        // What was copied, when it is a code or an address.
        Row::Join => type_on(
            row,
            online::clipboard()
                .and_then(|text| online::join_text(&text))
                .unwrap_or_default(),
        ),
        Row::Say => type_on(row, String::new()),
        Row::HostCode | Row::HostDirect if !lock(&ASKED).yes(row, Instant::now()) => {
            Some(t("online.again").to_owned())
        }
        // A switch, set like the menu's others ([`set_open_port`]).
        Row::OpenPort => None,
        Row::HostCode => {
            online::allow_port_mapping(c.open_port);
            online::go(&s.path, Ask::HostCode, &c.name).err()
        }
        Row::HostDirect => {
            online::allow_port_mapping(c.open_port);
            online::go(&s.path, Ask::HostDirect(c.port), &c.name).err()
        }
        Row::Copy => Some(match online::invite() {
            Some(text) if online::copy(&text) => format("online.done.copied", &[&text]),
            _ => t("online.err.copy").to_owned(),
        }),
        Row::Leave => {
            online::leave();
            Some(t("online.done.left").to_owned())
        }
    };
}

/// The text typed on `row`, taken with Enter.
fn take(s: &mut State, row: Row, text: &str) {
    s.menu.note = match row {
        Row::Name => {
            let name = online::printable(text, NAME_MAX);
            if name.is_empty() {
                None
            } else {
                set_config(
                    &s.path,
                    Config {
                        name,
                        ..config(&s.path)
                    },
                )
                .err()
                .map(|e| e.to_string())
            }
        }
        Row::Join => match online::join_text(text) {
            Some(text) => {
                let c = config(&s.path);
                online::allow_port_mapping(c.open_port);
                online::go(&s.path, Ask::Join(text), &c.name).err()
            }
            None => Some(t("online.err.join_text").to_owned()),
        },
        Row::Say if !text.trim().is_empty() && !online::say(text) => {
            Some(t("online.err.not_said").to_owned())
        }
        _ => None,
    };
}

/// A text being typed on a row.
struct Typing {
    row: Row,
    text: String,
    /// The keys down and the menu's actions held at the last poll: only a new press types.
    /// `None` until the first poll, so that the Enter that began it is not one.
    down: Option<(Vec<u8>, u32)>,
}

static TYPING: Mutex<Option<Typing>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Begins typing on `row` with `text` there already; what the foot of the menu says.
fn type_on(row: Row, text: String) -> Option<String> {
    *lock(&TYPING) = Some(Typing {
        row,
        text,
        down: None,
    });
    Some(t("online.typing").to_owned())
}

pub(super) fn stop_typing() {
    *lock(&TYPING) = None;
}

const VK_BACK: u8 = 0x08;
const VK_RETURN: u8 = 0x0D;
const VK_ESCAPE: u8 = 0x1B;
const VK_V: u8 = b'V';
/// Shift, Ctrl, Alt, the Windows keys and the menu's F1 type nothing.
const CTRL: [u8; 3] = [0x11, 0xA2, 0xA3];

#[derive(Debug, PartialEq)]
enum Typed {
    /// Nothing new; or the text changed.
    Same,
    Changed,
    Taken,
    Left,
}

impl Typing {
    /// A poll: `keys` down, `held` the menu's actions (a pad's A and B among them). `char_of`
    /// says what a key types and `pasted` what the clipboard holds.
    fn step(
        &mut self,
        held: u32,
        keys: &[u8],
        char_of: impl Fn(u8) -> Option<char>,
        pasted: impl Fn() -> Option<String>,
    ) -> Typed {
        let Some((down, was)) = self.down.replace((keys.to_vec(), held)) else {
            return Typed::Same;
        };
        // With no key down, Enter and Back are the pad's A and B.
        let by_pad = if keys.is_empty() && down.is_empty() {
            held & !was
        } else {
            0
        };
        let most = match self.row {
            Row::Name => NAME_MAX,
            Row::Say => SAY_MAX,
            _ => 120,
        };
        let mut out = Typed::Same;
        if by_pad & BACK != 0 {
            return Typed::Left;
        }
        if by_pad & CONFIRM != 0 {
            return Typed::Taken;
        }
        let ctrl = keys.iter().any(|k| CTRL.contains(k));
        for &key in keys.iter().filter(|k| !down.contains(k)) {
            match key {
                VK_RETURN => return Typed::Taken,
                VK_ESCAPE => return Typed::Left,
                VK_BACK => {
                    self.text.pop();
                }
                VK_V if ctrl => self
                    .text
                    .push_str(&online::printable(&pasted().unwrap_or_default(), most)),
                _ => match char_of(key).filter(|c| !c.is_control()) {
                    Some(c) => self.text.push(c),
                    None => continue,
                },
            }
            self.text = self.text.chars().take(most).collect();
            out = Typed::Changed;
        }
        out
    }
}

/// The menu's share of a poll while a text is typed: whether the menu shows something new, or
/// `None` when none is (or F1 just ended it: the menu closes as ever).
pub(super) fn typing(s: &mut State, held: u32, keys: &[u8]) -> Option<bool> {
    let mut guard = lock(&TYPING);
    let typing = guard.as_mut()?;
    if held & TOGGLE != 0 {
        *guard = None;
        return None;
    }
    let done = typing.step(held, keys, |key| typed_char(key, keys), online::clipboard);
    match done {
        Typed::Same => return Some(false),
        Typed::Changed => {}
        Typed::Left => {
            *guard = None;
            s.menu.note = None;
        }
        Typed::Taken => {
            let (row, text) = guard.take().map(|typed| (typed.row, typed.text))?;
            drop(guard);
            take(s, row, &text);
        }
    }
    Some(true)
}

/// What the key `vk` types on the player's keyboard, `keys` being those down with it.
#[cfg(windows)]
fn typed_char(vk: u8, keys: &[u8]) -> Option<char> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, GetKeyboardLayout, MAPVK_VK_TO_VSC, MapVirtualKeyExW, ToUnicodeEx,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };
    const CAPITAL: usize = 0x14;
    let mut state = [0u8; 256];
    for &key in keys {
        state[usize::from(key)] = 0x80;
        // Either Shift, Ctrl or Alt is the plain one too.
        if let 0xA0..=0xA5 = key {
            state[0x10 + usize::from(key - 0xA0) / 2] = 0x80;
        }
    }
    let mut out = [0u16; 4];
    // SAFETY: plain calls on the window in front (none: this thread's keyboard); `state` holds
    // the 256 bytes and `out` the four units the last call is told of. Flag 4: the thread's
    // keyboard state (a dead key half typed) is left as it is.
    let n = unsafe {
        state[CAPITAL] = (GetKeyState(CAPITAL as i32) & 1) as u8;
        let layout = GetKeyboardLayout(GetWindowThreadProcessId(
            GetForegroundWindow(),
            std::ptr::null_mut(),
        ));
        let scan = MapVirtualKeyExW(u32::from(vk), MAPVK_VK_TO_VSC, layout);
        ToUnicodeEx(
            u32::from(vk),
            scan,
            state.as_ptr(),
            out.as_mut_ptr(),
            out.len() as i32,
            4,
            layout,
        )
    };
    let units = out.get(..usize::try_from(n).ok()?)?;
    char::decode_utf16(units.iter().copied()).next()?.ok()
}

#[cfg(not(windows))]
fn typed_char(_: u8, _: &[u8]) -> Option<char> {
    None
}

/// Whether the tab, while it is the one shown, has something new to show without a key pressed
/// (a player came, a chat line): looked at twice a second.
pub(super) fn changed(s: &State, now: Instant) -> bool {
    static LAST: Mutex<(Option<Instant>, String)> = Mutex::new((None, String::new()));
    if !online::enabled() {
        return false;
    }
    let mut last = lock(&LAST);
    if last
        .0
        .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(500))
    {
        return false;
    }
    last.0 = Some(now);
    let tabs = super::look::tabs(s);
    if tabs.get(s.menu.look.tab).is_none_or(|tab| tab.name != TAB) {
        return false;
    }
    let shown = format!(
        "{}{}{:?}{:?}",
        online::status(),
        online::note(),
        online::players(),
        online::chat()
    );
    let new = shown != last.1;
    last.1 = shown;
    new
}

/// `online.ini`.
#[derive(Clone, Debug, PartialEq)]
struct Config {
    name: String,
    port: u16,
    /// `upnp = 1`: hosting may open a port on the router. Off unless the file says `1`.
    open_port: bool,
}

/// `name = ...`, `port = ...` and `upnp = ...`; anything else, or a value that is none, is as if
/// not there.
fn parse(text: &str) -> Config {
    let mut c = Config {
        name: "Player".to_owned(),
        port: online::PORT,
        open_port: false,
    };
    for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
        match key.trim() {
            "name" => {
                c.name = Some(online::printable(value, NAME_MAX))
                    .filter(|n| !n.is_empty())
                    .unwrap_or(c.name)
            }
            "port" => c.port = online::port(value).unwrap_or(c.port),
            "upnp" => c.open_port = value.trim() == "1",
            _ => {}
        }
    }
    c
}

static CONFIG: Mutex<Option<Config>> = Mutex::new(None);

/// The file as it stands: read once, then as changed here.
fn config(settings: &Path) -> Config {
    let read = || {
        parse(&std::fs::read_to_string(settings.with_file_name("online.ini")).unwrap_or_default())
    };
    lock(&CONFIG).get_or_insert_with(read).clone()
}

fn set_config(settings: &Path, to: Config) -> std::io::Result<()> {
    let text = format!(
        "name = {}\nport = {}\nupnp = {}\n",
        to.name,
        to.port,
        u8::from(to.open_port)
    );
    *lock(&CONFIG) = Some(to);
    super::save(&settings.with_file_name("online.ini"), &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_gives_the_name_and_port_and_the_defaults_otherwise() {
        let c = |name: &str, port| Config {
            name: name.to_owned(),
            port,
            open_port: false,
        };
        assert_eq!(parse(""), c("Player", online::PORT));
        assert_eq!(parse("name = Dave\r\nport = 9000\r\n"), c("Dave", 9000));
        assert_eq!(
            parse("name =   \nport = 80\nother = 1\nx"),
            c("Player", online::PORT)
        );
        assert_eq!(parse("name = abcdefghijklmnopq").name, "abcdefghijkl");
        assert_eq!(parse("name = a = b").name, "a = b");
        assert!(parse("upnp = 1").open_port);
        for text in ["", "upnp = 0", "upnp = yes", "upnp=", "upnp = 2"] {
            assert!(!parse(text).open_port, "{text}");
        }
    }

    #[test]
    fn the_rows_go_with_the_session() {
        let flat =
            |r: Vec<(&str, Vec<Row>)>| r.into_iter().flat_map(|(_, rows)| rows).collect::<Vec<_>>();
        assert_eq!(
            flat(rows(false, false, false, 0)),
            [
                Row::Status,
                Row::Name,
                Row::HostCode,
                Row::OpenPort,
                Row::HostDirect,
                Row::Join
            ]
        );
        assert_eq!(flat(rows(false, true, false, 0)), [Row::Status, Row::Leave]);
        assert_eq!(
            flat(rows(true, false, true, 2)),
            [
                Row::Status,
                Row::Copy,
                Row::Say,
                Row::Leave,
                Row::Player(0),
                Row::Player(1)
            ]
        );
        assert_eq!(
            flat(rows(true, false, false, 0)),
            [Row::Status, Row::Say, Row::Leave]
        );
    }

    /// Every row, section and word of the tab has its text.
    #[test]
    fn every_row_has_its_texts() {
        let has = |key: &str| {
            assert!(
                leonida_core::i18n::lookup(key).is_some(),
                "{key} has no text"
            )
        };
        let all = [
            Row::Status,
            Row::Name,
            Row::HostCode,
            Row::OpenPort,
            Row::HostDirect,
            Row::Join,
            Row::Copy,
            Row::Say,
            Row::Leave,
            Row::Player(0),
        ];
        for row in all {
            has(&format!("online.{}.about", key(row)));
            if !matches!(row, Row::Player(_)) {
                has(&format!("online.{}.label", key(row)));
            }
        }
        let words = "warning tab section.play section.session section.players do.host do.join do.write do.leave do.copy player.vehicle player.foot shows.code shows.direct \
            shows.join save again typing done.copied done.left done.ended status.off status.connecting status.alone \
            status.waiting status.players status.code err.off err.already err.broken err.no_game err.build err.hook err.saves \
            err.no_room err.full err.password err.no_answer err.other err.copy err.join_text err.not_said";
        words
            .split_whitespace()
            .for_each(|word| has(&format!("online.{word}")));
    }

    #[test]
    fn a_connection_is_made_at_the_second_enter_then_at_once() {
        let (mut asked, start) = (Asked::default(), Instant::now());
        let mut yes = |row, ms| asked.yes(row, start + Duration::from_millis(ms));
        assert!(!yes(Row::HostCode, 0));
        assert!(!yes(Row::HostCode, 200), "a double click");
        assert!(
            !yes(Row::HostDirect, 1000),
            "another way to host asks again"
        );
        assert!(yes(Row::HostDirect, 2000));
        assert!(yes(Row::HostDirect, 2001), "agreed to: not asked again");
        assert!(!yes(Row::HostCode, 3000));
        assert!(yes(Row::HostCode, 4000));
    }

    #[test]
    fn keys_type_once_each_and_enter_takes_the_text() {
        let char_of = |key: u8| key.is_ascii_uppercase().then(|| char::from(key));
        let none = || None;
        let mut typed = Typing {
            row: Row::Name,
            text: "A".into(),
            down: None,
        };
        // The Enter that began it is still down at the first poll, and let go at the next.
        assert_eq!(
            typed.step(CONFIRM, &[VK_RETURN], char_of, none),
            Typed::Same
        );
        assert_eq!(
            typed.step(CONFIRM, &[VK_RETURN], char_of, none),
            Typed::Same
        );
        assert_eq!(typed.step(0, &[], char_of, none), Typed::Same);
        assert_eq!(typed.step(0, b"B", char_of, none), Typed::Changed);
        assert_eq!(
            typed.step(0, b"B", char_of, none),
            Typed::Same,
            "held: typed once"
        );
        assert_eq!(typed.step(0, b"BC", char_of, none), Typed::Changed);
        assert_eq!(typed.text, "ABC");
        assert_eq!(typed.step(0, &[VK_BACK], char_of, none), Typed::Changed);
        assert_eq!(typed.step(0, &[0xA2], char_of, none), Typed::Same);
        assert_eq!(
            typed.step(0, &[0xA2, VK_V], char_of, || Some(
                "defghijklmnopq\r\nx".into()
            )),
            Typed::Changed
        );
        assert_eq!(typed.text, "ABdefghijklm");
        assert_eq!(typed.step(0, &[], char_of, none), Typed::Same);
        assert_eq!(
            typed.step(CONFIRM, &[VK_RETURN], char_of, none),
            Typed::Taken
        );
    }

    #[test]
    fn a_pads_a_takes_the_text_and_its_b_leaves_it() {
        let step = |t: &mut Typing, held| t.step(held, &[], |_| None, || None);
        let mut typed = Typing {
            row: Row::Join,
            text: "K7M-9P2".into(),
            down: None,
        };
        assert_eq!(step(&mut typed, CONFIRM), Typed::Same);
        assert_eq!(step(&mut typed, 0), Typed::Same);
        assert_eq!(step(&mut typed, CONFIRM), Typed::Taken);
        assert_eq!(step(&mut typed, BACK), Typed::Left);
    }
}
