//! F1's Online tab (`crate::online`): its rows, what Enter does on each, the text typed on one,
//! and `online.ini` beside `settings.ini` (the name, the port of a direct session, whether a port
//! may be opened on the router, the most players, and what a session shows over the game). The chat
//! key too, which types a line with F1 closed ([`over_game`]).

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use leonida_core::i18n::{format, text as t};

use leonida_menu::settings::{Control, Tone};

use super::State;
use super::menu::{BACK, CONFIRM, Swallow, TOGGLE};
use crate::modules::gameinput::mouse;
use crate::online::{self, Ask, Mode, NAME_MAX, PLAYERS_LEAST, PLAYERS_MOST, Rules, SAY_MAX};
use crate::online_hud;

pub(super) const TAB: &str = "online.tab";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Row {
    /// The session in one line; Enter does nothing.
    Status,
    Name,
    /// What the player's session is to be: free roam or the story, for how many.
    Mode,
    /// The story, told of while it cannot be chosen yet.
    StorySoon,
    /// The most players of a free roam session.
    Players,
    /// Whether the players may shoot each other: the host's, before the session and in it.
    Shoot,
    /// The same as a guest sees it.
    ShootTold,
    /// Hosts with a room code.
    HostCode,
    /// Whether hosting may open a port on the router (UPnP, NAT-PMP); off until the player says so.
    OpenPort,
    /// Hosts by this PC's address.
    HostDirect,
    Join,
    /// Yes to the story the host plays, which joining alone is not.
    StoryYes,
    /// Nobody hurts this player, nor they anybody.
    Untouched,
    /// The host starts a race, or stops it; what a guest sees of that.
    Race,
    RaceTold,
    /// The code (or address) to the clipboard.
    Copy,
    Say,
    Leave,
    /// Another player, by the place in the list.
    Player(usize),
    /// What a session shows over the game (`crate::online_hud`): the names over the players, the
    /// card that lists them, the messages.
    Names,
    Card,
    Messages,
}

impl Row {
    /// A row that is on or off ([`switch`]).
    pub(super) fn is_switch(self) -> bool {
        matches!(
            self,
            Row::OpenPort | Row::Names | Row::Card | Row::Messages | Row::Shoot | Row::Untouched
        )
    }

    /// A row with a value: on or off, or one of a few ([`values`]).
    pub(super) fn has_values(self) -> bool {
        self.is_switch() || matches!(self, Row::Mode | Row::Players)
    }

    /// A row that only tells something.
    pub(super) fn is_told(self) -> bool {
        matches!(
            self,
            Row::Status | Row::StorySoon | Row::Player(_) | Row::ShootTold | Row::RaceTold
        )
    }

    pub(super) fn on_by_default(self) -> bool {
        matches!(self, Row::Names | Row::Card | Row::Messages)
    }
}

/// The tab's sections now; none with `LEONIDA_ONLINE=0`, and the tab is not there.
pub(super) fn sections() -> Vec<(&'static str, Vec<Row>)> {
    if !online::enabled() {
        return Vec::new();
    }
    #[cfg(test)]
    if let Some((now, _)) = &*lock(&tests::PRETENDED) {
        return rows(now);
    }
    rows(&Now {
        on: online::active(),
        connecting: online::connecting(),
        host: online::hosting(),
        mode: online::mode(),
        // (Where no story can be played there is nothing to say yes to.)
        offered: online::story_open() && online::story_offered().is_some(),
        invite: online::invite().is_some(),
        players: online::players().len(),
        chosen: lock(&CHOSEN).mode,
        story_open: online::story_open(),
    })
}

/// What the rows depend on.
#[derive(Clone, Copy, Default)]
struct Now {
    on: bool,
    connecting: bool,
    host: bool,
    /// None at the door: the guest has not said yes to the story yet, or its host has not said.
    mode: Option<Mode>,
    offered: bool,
    invite: bool,
    players: usize,
    /// The mode chosen for a session of the player's own.
    chosen: Mode,
    /// Whether the story can be chosen.
    story_open: bool,
}

fn rows(now: &Now) -> Vec<(&'static str, Vec<Row>)> {
    let screen = ("online.section.screen", vec![Row::Names, Row::Card, Row::Messages]);
    if now.connecting {
        return vec![("online.section.session", vec![Row::Status, Row::Leave]), screen];
    }
    if !now.on {
        let mut host = vec![Row::Mode];
        host.extend((!now.story_open).then_some(Row::StorySoon));
        // (A story has its own number of players.)
        host.extend((now.chosen == Mode::Free).then_some(Row::Players));
        host.extend([Row::Shoot, Row::HostCode, Row::OpenPort, Row::HostDirect]);
        return vec![
            ("online.section.play", vec![Row::Status, Row::Name, Row::Join]),
            ("online.section.host", host),
            screen,
        ];
    }
    let mut session = vec![Row::Status];
    session.extend(now.offered.then_some(Row::StoryYes));
    if now.mode.is_none() {
        session.push(Row::Leave);
        return vec![("online.section.session", session), screen];
    }
    session.extend(now.invite.then_some(Row::Copy));
    session.extend([Row::Say, Row::Leave]);
    let rules = if now.host {
        vec![Row::Shoot, Row::Untouched, Row::Race]
    } else {
        vec![Row::ShootTold, Row::Untouched, Row::RaceTold]
    };
    vec![
        ("online.section.session", session),
        ("online.section.rules", rules),
        (
            "online.section.players",
            (0..now.players).map(Row::Player).collect(),
        ),
        screen,
    ]
}

/// What the player chose for their own next session: free roam and no shooting at every start of
/// the game; the most players is kept (`online.ini`).
struct Chosen {
    mode: Mode,
    shoot: bool,
}

static CHOSEN: Mutex<Chosen> = Mutex::new(Chosen {
    mode: Mode::Free,
    shoot: false,
});

fn rules(c: &Config) -> Rules {
    let chosen = lock(&CHOSEN);
    Rules {
        mode: chosen.mode,
        players: c.players,
        shoot: chosen.shoot,
    }
}

/// The values of a row that has some and is no switch: their names, the one it has and its
/// default.
pub(super) fn values(settings: &Path, row: Row) -> (Vec<String>, usize, usize) {
    match row {
        Row::Mode => {
            let now = lock(&CHOSEN).mode;
            let at = Mode::ALL.iter().position(|m| *m == now).unwrap_or(0);
            (Mode::ALL.iter().map(|m| m.text()).collect(), at, 0)
        }
        Row::Players => {
            let all: Vec<u8> = (PLAYERS_LEAST..=PLAYERS_MOST).collect();
            let now = config(settings).players;
            let at = all.iter().position(|n| *n == now).unwrap_or(all.len() - 1);
            (all.iter().map(u8::to_string).collect(), at, all.len() - 1)
        }
        _ => (Vec::new(), 0, 0),
    }
}

/// Which of [`values`] cannot be chosen yet; empty: all can.
pub(super) fn dimmed(row: Row) -> Vec<bool> {
    match row {
        Row::Mode => Mode::ALL.iter().map(|m| !m.can_be_chosen()).collect(),
        _ => Vec::new(),
    }
}

/// The row takes the value of [`values`] at `to`.
pub(super) fn set_value(s: &mut State, row: Row, to: usize) {
    match row {
        Row::Mode => {
            let Some(mode) = Mode::ALL.get(to) else { return };
            if mode.can_be_chosen() {
                lock(&CHOSEN).mode = *mode;
            } else {
                s.menu.note = Some(t("online.mode.not_yet").to_owned());
            }
        }
        Row::Players => {
            let players = PLAYERS_LEAST.saturating_add(to.min(usize::from(PLAYERS_MOST)) as u8);
            let to = Config {
                players: players.min(PLAYERS_MOST),
                ..config(&s.path)
            };
            s.menu.note = set_config(&s.path, to).err().map(|e| e.to_string());
        }
        _ => {}
    }
}

/// The row's texts in the locales are `online.<this>.label` and `.about`.
fn key(row: Row) -> &'static str {
    match row {
        Row::Status => "status",
        Row::Name => "name",
        Row::Mode => "mode",
        Row::StorySoon => "story_soon",
        Row::Players => "most_players",
        Row::Shoot => "shoot",
        Row::ShootTold => "shoot_told",
        Row::StoryYes => "story_yes",
        Row::Untouched => "untouched",
        Row::Race => "race",
        Row::RaceTold => "race_told",
        Row::HostCode => "host_code",
        Row::OpenPort => "open_port",
        Row::HostDirect => "host_direct",
        Row::Join => "join",
        Row::Copy => "copy",
        Row::Say => "say",
        Row::Leave => "leave",
        Row::Player(_) => "player",
        Row::Names => "names",
        Row::Card => "card",
        Row::Messages => "messages",
    }
}

/// The row's name; another player's is theirs.
pub(super) fn label(row: Row) -> String {
    match row {
        Row::Player(i) => online::players().into_iter().nth(i).map(|p| p.name).unwrap_or_default(),
        Row::StoryYes => {
            let story = Mode::Story(online::story_offered().unwrap_or(2)).text();
            format("online.story_yes.label", &[&story])
        }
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
    #[cfg(test)]
    if row == Row::Status && let Some((_, status)) = &*lock(&tests::PRETENDED) {
        return status.clone();
    }
    match row {
        Row::Status => online::status(),
        Row::Name => config(settings).name,
        Row::Copy => t("online.do.copy").to_owned(),
        Row::HostCode | Row::HostDirect => t("online.do.host").to_owned(),
        Row::Join => t("online.do.join").to_owned(),
        Row::Say => t("online.do.write").to_owned(),
        Row::Leave => t("online.do.leave").to_owned(),
        Row::StorySoon => t("online.story_soon").to_owned(),
        Row::StoryYes => t("online.do.join").to_owned(),
        Row::Race => t(if online::racing() { "online.do.stop" } else { "online.do.start" }).to_owned(),
        Row::ShootTold => t(if online::shooting() { "menu.choice.on" } else { "menu.choice.off" }).to_owned(),
        Row::RaceTold => t(if online::racing() { "online.race.on" } else { "online.race.none" }).to_owned(),
        _ if row.has_values() => String::new(),
        Row::Player(i) => match online::players().into_iter().nth(i) {
            Some(p) if p.in_vehicle => t("online.player.vehicle").to_owned(),
            Some(_) => t("online.player.foot").to_owned(),
            None => String::new(),
        },
        _ => String::new(),
    }
}

pub(super) fn control(row: Row) -> Control {
    match row {
        _ if row.is_told() => Control::Info,
        Row::Name => Control::Text,
        Row::Mode => Control::Choice,
        Row::Players => Control::Slider,
        _ if row.is_switch() => Control::Switch,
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
    // What playing the story together is, to who chooses it and to who is asked into it.
    let story_chosen = row == Row::Mode && lock(&CHOSEN).mode != Mode::Free;
    if row == Row::StorySoon || row == Row::StoryYes || (row == Row::Mode && online::story_open()) {
        let tone = if story_chosen || row == Row::StoryYes { Tone::Warn } else { Tone::Info };
        out.push((t("online.story.host_plays").to_owned(), Tone::Info));
        out.push((t("online.story.own_mission").to_owned(), tone));
        out.push((t("online.story.save").to_owned(), Tone::Info));
    }
    if online::active() && let Some(n) = online::story_offered() {
        let said = if online::story_open() { "online.story.asked" } else { "online.story.beside" };
        if row != Row::StoryYes {
            out.push((format(said, &[&Mode::Story(n).text()]), Tone::Warn));
        }
    }
    let note = online::note();
    if !note.is_empty() {
        out.push((note, Tone::Info));
    }
    out.extend(online::left_out().into_iter().map(|said| (said, Tone::Warn)));
    out.extend(online::chat().into_iter().map(|said| (said.replace('\t', " "), Tone::Info)));
    out
}

/// Whether a switch ([`Row::is_switch`]) is on.
pub(super) fn switch(settings: &Path, row: Row) -> bool {
    let c = config(settings);
    match row {
        Row::OpenPort => c.open_port,
        Row::Names => c.screen.names,
        Row::Card => c.screen.card,
        Row::Messages => c.screen.messages,
        Row::Shoot if online::active() => online::shooting(),
        Row::Shoot => lock(&CHOSEN).shoot,
        Row::Untouched => online::untouched(),
        _ => false,
    }
}

pub(super) fn set_switch(s: &mut State, row: Row, on: bool) {
    let mut to = config(&s.path);
    match row {
        Row::OpenPort => to.open_port = on,
        Row::Names => to.screen.names = on,
        Row::Card => to.screen.card = on,
        Row::Messages => to.screen.messages = on,
        Row::Shoot => {
            lock(&CHOSEN).shoot = on;
            online::set_shooting(on);
            return;
        }
        Row::Untouched => {
            online::set_untouched(on);
            return;
        }
        _ => return,
    }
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

    /// [`Asked::yes`] for a row that asks again the next time.
    fn yes_each_time(&mut self, row: Row, now: Instant) -> bool {
        let yes = self.yes(row, now);
        self.agreed.retain(|r| *r != row);
        yes
    }
}

/// Enter on a row.
pub(super) fn run(s: &mut State, row: Row) {
    let c = config(&s.path);
    if !matches!(row, Row::HostCode | Row::HostDirect | Row::StoryYes) {
        lock(&ASKED).row = None;
    }
    s.menu.note = match row {
        Row::Status | Row::StorySoon | Row::Player(_) | Row::ShootTold | Row::RaceTold => None,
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
        // The second yes, each time: another host's story is another one.
        Row::StoryYes if !lock(&ASKED).yes_each_time(row, Instant::now()) => {
            Some(t("online.again").to_owned())
        }
        Row::StoryYes => {
            (!online::accept_story()).then(|| t("online.err.no_story").to_owned())
        }
        Row::Race => {
            online::race(!online::racing());
            None
        }
        // Values, set like the menu's others ([`set_switch`], [`set_value`]).
        Row::OpenPort | Row::Names | Row::Card | Row::Messages | Row::Shoot | Row::Untouched => None,
        Row::Mode | Row::Players => None,
        Row::HostCode => {
            online::allow_port_mapping(c.open_port);
            online::go(&s.path, Ask::HostCode, &c.name, rules(&c)).err()
        }
        Row::HostDirect => {
            online::allow_port_mapping(c.open_port);
            online::go(&s.path, Ask::HostDirect(c.port), &c.name, rules(&c)).err()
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

/// The session as the tab's rows would, for a test that has no keyboard (the game actions' `online`): `host`
/// (a room code), `host:<port>` (by this PC's address), `join:<code or address>`, `leave`, `status`; before
/// hosting `mode:free`, `mode:2` or `mode:4` (the story, where it is open); `shoot:0` or `1`, `untouched:0` or `1`,
/// `race:1` or `0`, and `story:yes`, a guest's yes to the host's story. With the tab's own name and its choice about
/// the router's port. The session in one line, then what was said last.
pub fn asked(what: &str) -> Result<String, String> {
    let path = super::state()
        .as_ref()
        .map(|s| s.path.clone())
        .ok_or("the settings menu is not there")?;
    let c = config(&path);
    let ask = match what.split_once(':') {
        None if what == "status" => None,
        None if what == "leave" => {
            online::leave();
            None
        }
        None if what == "host" => Some(Ask::HostCode),
        Some(("mode", n)) => {
            let mode = n.parse().map_or(Mode::Free, Mode::Story);
            if !Mode::ALL.contains(&mode) || !mode.can_be_chosen() {
                return Err(t("online.mode.not_yet").to_owned());
            }
            lock(&CHOSEN).mode = mode;
            None
        }
        Some(("shoot", n)) => {
            lock(&CHOSEN).shoot = n == "1";
            online::set_shooting(n == "1");
            None
        }
        Some(("untouched", n)) => {
            online::set_untouched(n == "1");
            None
        }
        Some(("race", n)) => {
            online::race(n == "1");
            None
        }
        Some(("story", "yes")) => {
            if !online::accept_story() {
                return Err(t("online.err.no_story").to_owned());
            }
            None
        }
        Some(("host", port)) => Some(Ask::HostDirect(
            port.parse().map_err(|_| format!("{port} is not a port"))?,
        )),
        Some(("join", to)) => Some(Ask::Join(
            online::join_text(to).ok_or_else(|| t("online.err.join_text").to_owned())?,
        )),
        _ => {
            return Err(format!(
                "{what}: not host, host:<port>, join:<code or address>, leave, status, mode:<free, 2 or 4>, \
                 shoot:<0 or 1>, untouched:<0 or 1>, race:<0 or 1> or story:yes"
            ));
        }
    };
    if let Some(ask) = ask {
        online::allow_port_mapping(c.open_port);
        online::go(&path, ask, &c.name, rules(&c))?;
    }
    Ok(format!("{} | {}", online::status(), online::note()))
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
                online::go(&s.path, Ask::Join(text), &c.name, rules(&c)).err()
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

/// The chat line typed over the game, F1 closed ([`over_game`]).
struct Chat {
    line: Option<Typing>,
    /// The chat's key was down at the last poll.
    down: bool,
}

static CHAT: Mutex<Chat> = Mutex::new(Chat {
    line: None,
    down: false,
});
/// Whether [`CHAT`] has a line, for who only asks that.
static CHATTING: AtomicBool = AtomicBool::new(false);

pub(super) fn chatting() -> bool {
    CHATTING.load(Ordering::Relaxed)
}

/// The chat line being typed over the game, as far as it is.
pub(crate) fn draft() -> Option<String> {
    if !chatting() {
        return None;
    }
    lock(&CHAT).line.as_ref().map(|typed| typed.text.clone())
}

/// The keys that open the chat, as shown; none when none does.
pub(crate) fn chat_key() -> Option<String> {
    mouse::binding_text("online_chat").filter(|key| key != "none")
}

/// What a poll did with the chat over the game.
#[derive(Debug, PartialEq)]
enum Over {
    /// Nothing: the poll is the title's.
    Idle,
    /// A line begins or goes on.
    Kept,
    /// Enter: the line to say.
    Say(String),
    /// Left with Escape, or the session ended.
    Left,
    /// F1: the line goes and the menu opens.
    Menu,
}

impl Chat {
    /// A poll while a session is `on` or not: the chat's key is `down`, `held` the menu's actions
    /// and `keys` the keys down.
    fn poll(
        &mut self,
        on: bool,
        down: bool,
        held: u32,
        keys: &[u8],
        char_of: impl Fn(u8) -> Option<char>,
        pasted: impl Fn() -> Option<String>,
    ) -> Over {
        let pressed = !std::mem::replace(&mut self.down, down) && down;
        let Some(line) = &mut self.line else {
            if !on || !pressed || held & TOGGLE != 0 {
                return Over::Idle;
            }
            self.line = Some(Typing {
                row: Row::Say,
                text: String::new(),
                down: None,
            });
            return Over::Kept;
        };
        if held & TOGGLE != 0 {
            self.line = None;
            return Over::Menu;
        }
        let done = if on {
            line.step(held, keys, char_of, pasted)
        } else {
            Typed::Left
        };
        match done {
            Typed::Same | Typed::Changed => return Over::Kept,
            Typed::Taken | Typed::Left => {}
        }
        match self.line.take() {
            Some(line) if done == Typed::Taken => Over::Say(line.text),
            _ => Over::Left,
        }
    }
}

/// A poll with F1 closed: the chat's key begins a line in a session, and the keys that follow are
/// typed until Enter says it or Escape leaves it. Whether the title is to get nothing of this
/// poll. Without a session, two loads.
pub(super) fn over_game(
    s: &mut State,
    held: u32,
    pad_buttons: u32,
    raw_vks: &[u8],
    now: Instant,
) -> bool {
    let on = online::active();
    if !on && !chatting() {
        return false;
    }
    // The trainer's own text (a search) takes the letters too.
    let down = mouse::chat_key_held(raw_vks) && (chatting() || !leonida_menu::typing());
    let done = {
        let mut chat = lock(&CHAT);
        let done = chat.poll(on, down, held, raw_vks, |key| typed_char(key, raw_vks), online::clipboard);
        CHATTING.store(chat.line.is_some(), Ordering::Relaxed);
        done
    };
    match done {
        Over::Idle | Over::Menu => return false,
        Over::Kept => return true,
        Over::Say(text) if !text.trim().is_empty() && !online::say(&text) => {
            online_hud::tell(t("online.err.not_said").to_owned());
        }
        Over::Say(_) | Over::Left => {}
    }
    // The keys that ended it are the title's only once let go.
    s.menu.swallow = Some(Swallow::start(held, pad_buttons, raw_vks, now));
    true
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
        "{}{}{}{}{}{:?}{:?}",
        online::status(),
        online::note(),
        online::shooting(),
        online::untouched(),
        online::racing(),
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
    /// `players`: the most in a session of the player's own.
    players: u8,
    /// `names`, `card`, `messages`: what a session shows over the game. On unless the file says `0`.
    screen: online_hud::Screen,
}

/// `name = ...`, `port = ...`, `upnp = ...` and what is shown over the game; anything else, or a
/// value that is none, is as if not there.
fn parse(text: &str) -> Config {
    let mut c = Config {
        name: "Player".to_owned(),
        port: online::PORT,
        open_port: false,
        players: PLAYERS_MOST,
        screen: online_hud::Screen::default(),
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
            "players" => {
                let read = value.trim().parse().ok();
                c.players = read.filter(|n| (PLAYERS_LEAST..=PLAYERS_MOST).contains(n)).unwrap_or(c.players);
            }
            "names" => c.screen.names = value.trim() != "0",
            "card" => c.screen.card = value.trim() != "0",
            "messages" => c.screen.messages = value.trim() != "0",
            _ => {}
        }
    }
    c
}

static CONFIG: Mutex<Option<Config>> = Mutex::new(None);

/// The file as it stands: read once, then as changed here.
fn config(settings: &Path) -> Config {
    let read = || {
        let c = parse(&std::fs::read_to_string(settings.with_file_name("online.ini")).unwrap_or_default());
        online_hud::set_screen(c.screen);
        c
    };
    lock(&CONFIG).get_or_insert_with(read).clone()
}

fn set_config(settings: &Path, to: Config) -> std::io::Result<()> {
    let text = written(&to);
    online_hud::set_screen(to.screen);
    *lock(&CONFIG) = Some(to);
    super::save(&settings.with_file_name("online.ini"), &text)
}

fn written(c: &Config) -> String {
    format!(
        "name = {}\nport = {}\nupnp = {}\nplayers = {}\nnames = {}\ncard = {}\nmessages = {}\n",
        c.name,
        c.port,
        u8::from(c.open_port),
        c.players,
        u8::from(c.screen.names),
        u8::from(c.screen.card),
        u8::from(c.screen.messages),
    )
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A session for the pictures of the tab alone: what it is, and its line.
    pub(super) static PRETENDED: Mutex<Option<(Now, String)>> = Mutex::new(None);

    /// The tab in each state a session puts it in, for `super::cards`' previews: `shot` with a name
    /// for the picture and the row to be on.
    pub(in crate::settings) fn in_each_state(mut shot: impl FnMut(&str, Row)) {
        let story = Mode::Story(2);
        let line = |parts: &[String]| parts.join(" \u{b7} ");
        let players = format("online.status.players", &[&2]);
        let code = format("online.status.code", &[&"K7M-9P2"]);
        let on = Now { on: true, mode: Some(Mode::Free), ..Now::default() };
        let free = line(&[players.clone(), Mode::Free.text(), code.clone()]);
        let host = Now { host: true, invite: true, ..on };
        let door = Now { mode: None, offered: true, ..on };
        let asked = line(&[players, format("online.status.offered", &[&story.text()]), code]);
        let states = [
            (None, "mode", if online::story_open() { Row::Mode } else { Row::StorySoon }),
            (None, "players", Row::Players),
            (None, "shoot", Row::Shoot),
            (Some((host, free.clone())), "host-race", Row::Race),
            (Some((host, free.clone())), "host-shoot", Row::Shoot),
            (Some((on, free)), "guest", Row::Untouched),
            (Some((door, asked)), "door", Row::StoryYes),
        ];
        for (state, name, row) in states {
            *lock(&PRETENDED) = state;
            shot(name, row);
        }
        *lock(&PRETENDED) = None;
    }

    #[test]
    fn the_file_gives_the_name_and_port_and_the_defaults_otherwise() {
        let c = |name: &str, port| Config {
            name: name.to_owned(),
            port,
            open_port: false,
            players: PLAYERS_MOST,
            screen: online_hud::Screen::default(),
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
        let players = |text: &str| parse(text).players;
        assert_eq!((players("players = 2"), players("players=4 ")), (2, 4));
        for text in ["", "players = 1", "players = 9", "players = 300", "players = x"] {
            assert_eq!(players(text), PLAYERS_MOST, "{text}");
        }
    }

    #[test]
    fn what_is_shown_over_the_game_is_on_until_turned_off_and_kept() {
        let shown = |text: &str| {
            let s = parse(text).screen;
            (s.names, s.card, s.messages)
        };
        assert_eq!(shown(""), (true, true, true), "files from before have none of them");
        assert_eq!(shown("names = 0\nmessages=0"), (false, true, false));
        assert_eq!(shown("card = 0"), (true, false, true));
        for text in ["", "names = 0", "card = 0\nupnp = 1\nplayers = 3", "messages = 0\nname = Dave\nport = 9000"] {
            let c = parse(text);
            assert_eq!(parse(&written(&c)), c, "{text}");
        }
    }

    #[test]
    fn the_chat_key_types_a_line_over_the_game_until_enter_escape_or_f1() {
        let char_of = |key: u8| key.is_ascii_uppercase().then(|| char::from(key));
        let mut chat = Chat {
            line: None,
            down: false,
        };
        let mut poll = |on, held, keys: &[u8]| {
            let down = keys.contains(&b'Y');
            chat.poll(on, down, held, keys, char_of, || None)
        };
        assert_eq!(poll(false, 0, b"Y"), Over::Idle, "no session");
        assert_eq!(poll(true, 0, b"Y"), Over::Idle, "held since before it: no press");
        assert_eq!(poll(true, 0, b"W"), Over::Idle, "the title's");
        // Every poll from the press on is kept from the title, and the key itself types nothing.
        for keys in [&b"WY"[..], b"WY", b"W", b"", b"O", b"", b"Y"] {
            assert_eq!(poll(true, 0, keys), Over::Kept);
        }
        assert_eq!(poll(true, CONFIRM, &[VK_RETURN]), Over::Say("OY".to_owned()));
        assert_eq!(poll(true, CONFIRM, &[VK_RETURN]), Over::Idle);
        // Escape, F1, and a session that ends.
        assert_eq!(poll(true, 0, b"Y"), Over::Kept);
        assert_eq!(poll(true, 0, b""), Over::Kept);
        assert_eq!(poll(true, BACK, &[VK_ESCAPE]), Over::Left);
        assert_eq!(poll(true, 0, b"Y"), Over::Kept);
        assert_eq!(poll(true, TOGGLE, &[0x70]), Over::Menu);
        assert_eq!(poll(true, 0, b"Y"), Over::Kept);
        assert_eq!(poll(false, 0, b"Y"), Over::Left);
        assert!(chat.line.is_none());
    }

    /// Without a session the chat key is the title's, whatever is down.
    #[test]
    fn without_a_session_no_key_is_kept_from_the_title() {
        let mut s = super::super::cards::tests::state(None);
        for keys in [&[][..], b"Y", b"YA", &[VK_RETURN]] {
            assert!(!over_game(&mut s, 0, 0, keys, Instant::now()));
        }
        assert!(!chatting() && draft().is_none() && s.menu.swallow.is_none());
    }

    #[test]
    fn the_rows_go_with_the_session() {
        // What is shown over the game is last, whatever goes on.
        let flat = |mut r: Vec<(&str, Vec<Row>)>| {
            let last = r.pop().expect("its sections");
            assert_eq!(last, ("online.section.screen", vec![Row::Names, Row::Card, Row::Messages]));
            r.into_iter().flat_map(|(_, rows)| rows).collect::<Vec<_>>()
        };
        let off = Now::default();
        let host = [Row::Shoot, Row::HostCode, Row::OpenPort, Row::HostDirect];
        let off = Now { story_open: true, ..off };
        let before = [Row::Status, Row::Name, Row::Join, Row::Mode];
        assert_eq!(flat(rows(&off)), [&before[..], &[Row::Players], &host].concat());
        let story = Now { chosen: Mode::Story(2), ..off };
        assert_eq!(flat(rows(&story)), [&before[..], &host].concat(), "a story has its number");
        let soon = flat(rows(&Now { story_open: false, ..off }));
        assert_eq!(soon[3..6], [Row::Mode, Row::StorySoon, Row::Players], "said to be coming");
        let connecting = Now { connecting: true, ..off };
        assert_eq!(flat(rows(&connecting)), [Row::Status, Row::Leave]);
        let on = Now { on: true, mode: Some(Mode::Free), ..off };
        assert_eq!(
            flat(rows(&Now { host: true, invite: true, players: 2, ..on })),
            [
                Row::Status,
                Row::Copy,
                Row::Say,
                Row::Leave,
                Row::Shoot,
                Row::Untouched,
                Row::Race,
                Row::Player(0),
                Row::Player(1)
            ]
        );
        // A guest is told the host's rules, and can only keep out of the shooting.
        let guest = [Row::Status, Row::Say, Row::Leave, Row::ShootTold, Row::Untouched, Row::RaceTold];
        assert_eq!(flat(rows(&on)), guest);
        // At the door: the mode, yes or leave.
        let door = Now { mode: None, offered: true, players: 1, ..on };
        assert_eq!(flat(rows(&door)), [Row::Status, Row::StoryYes, Row::Leave]);
        assert_eq!(flat(rows(&Now { offered: false, ..door })), [Row::Status, Row::Leave]);
        // A story offered while in free roam: asked, and the rest goes on.
        let later = flat(rows(&Now { offered: true, ..on }));
        assert_eq!(later[..3], [Row::Status, Row::StoryYes, Row::Say]);
    }

    /// Both of a story's yeses: joining, then the row, which has to be read each time.
    #[test]
    fn a_story_is_agreed_to_at_the_second_enter_each_time() {
        let (mut asked, start) = (Asked::default(), Instant::now());
        let mut yes = |ms| asked.yes_each_time(Row::StoryYes, start + Duration::from_millis(ms));
        assert!(!yes(0) && !yes(200), "a double click");
        assert!(yes(1000));
        assert!(!yes(2000), "another story");
        assert!(yes(3000));
    }

    #[test]
    fn the_modes_are_shown_and_a_closed_one_cannot_be_chosen() {
        let mut s = super::super::cards::tests::state(None);
        let (names, at, default) = values(&s.path, Row::Mode);
        assert_eq!((names.len(), at, default), (3, 0, 0));
        assert_eq!(names[0], t("online.mode.free"));
        let closed = !online::story_open();
        assert_eq!(dimmed(Row::Mode), [false, closed, closed]);
        if closed {
            assert_eq!(names[1], format("online.mode.story", &[&2]));
            set_value(&mut s, Row::Mode, 1);
            assert_eq!(lock(&CHOSEN).mode, Mode::Free);
            assert_eq!(s.menu.note.as_deref(), Some(t("online.mode.not_yet")));
        }
        let (names, _, default) = values(&s.path, Row::Players);
        assert_eq!((names.first().map(String::as_str), names[default].as_str()), (Some("2"), "8"));
    }

    /// The texts of the modes, the rules and the race are in every language, and none is another's
    /// left as it was.
    #[test]
    fn the_modes_are_said_in_every_language() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        let read = |lang: &str| {
            let text = std::fs::read_to_string(folder.join(format!("{lang}.json"))).expect(lang);
            text.lines()
                .filter_map(|l| l.trim().trim_end_matches(',').split_once("\": \""))
                .map(|(k, v)| (k.trim_start_matches('"').to_owned(), v.trim_end_matches('"').to_owned()))
                .collect::<std::collections::HashMap<_, _>>()
        };
        let en = read("en");
        let ours = |k: &&String| {
            ["online.mode.", "online.story", "online.shoot", "online.race", "online.untouched", "online.most_players", "online.hud.race"]
                .iter()
                .any(|p| k.starts_with(p))
        };
        let keys: Vec<&String> = en.keys().filter(ours).collect();
        assert!(keys.len() >= 30, "{}", keys.len());
        for lang in ["de", "es", "fr", "it", "pl", "pt-BR", "ru", "tr", "zh-CN", "zh-TW"] {
            let there = read(lang);
            for key in &keys {
                let said = there.get(*key).unwrap_or_else(|| panic!("{lang} has no {key}"));
                assert_eq!(said.matches("{0}").count(), en[*key].matches("{0}").count(), "{lang} {key}");
                if key.ends_with(".about") || key.starts_with("online.story.") {
                    assert_ne!(*said, en[*key], "{lang} {key} is still English");
                }
            }
        }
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
            Row::Names,
            Row::Card,
            Row::Messages,
            Row::Mode,
            Row::StorySoon,
            Row::Players,
            Row::Shoot,
            Row::ShootTold,
            Row::StoryYes,
            Row::Untouched,
            Row::Race,
            Row::RaceTold,
        ];
        for row in all {
            has(&format!("online.{}.about", key(row)));
            if !matches!(row, Row::Player(_)) {
                has(&format!("online.{}.label", key(row)));
            }
        }
        let words = "story_soon mode.free mode.story mode.not_yet story.host_plays story.own_mission story.save \
            story.asked story.beside status.offered section.host section.rules do.start do.stop race.on race.none \
            hud.race hud.race.go hud.race.finish hud.race.won hud.shoot.on hud.shoot.off \
            err.no_point err.no_race err.no_story hud.joined hud.left hud.you hud.more hud.key hud.write section.screen \
            warning partly tab section.play section.session section.players do.host do.join do.write do.leave do.copy player.vehicle player.foot shows.code shows.direct \
            shows.join save again typing done.copied done.left done.ended status.off status.connecting status.alone \
            status.waiting status.players status.code err.off err.already err.broken err.no_game err.build err.hook err.saves no_saves \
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
