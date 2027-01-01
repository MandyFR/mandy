//! F1's Online tab (`crate::online`): three short pages in one tab (join or create, create, the
//! session), what Enter does on each row, the text typed on one, and `online.ini` beside
//! `settings.ini` (the name, the port of a direct session, whether a port may be opened on the
//! router, the most players, what is everybody's, and what a session shows over the game).
//! The chat key too, which types a line with F1 closed ([`over_game`]).

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use leonida_core::i18n::{format, text as t};

use leonida_menu::settings::{Aside, Control, Tone};

use super::State;
use super::menu::{BACK, CONFIRM, Swallow, TOGGLE};
use crate::modules::gameinput::mouse;
use crate::online::together::HeldAs;
use crate::online::{self, Ask, FriendPin, Mode, NAME_MAX, PLAYERS_LEAST, PLAYERS_MOST, Rules, SAY_MAX};
use crate::online_hud;

pub(super) const TAB: &str = "online.tab";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Row {
    Name,
    Join,
    /// Opens the page that creates a session.
    New,
    /// What the player's session is to be: free roam or the story, for how many.
    Mode,
    /// The most players of a free roam session.
    Players,
    /// Whether the players may shoot each other: the host's, before the session and in it.
    Shoot,
    /// Hosts with a room code.
    HostCode,
    /// The rows seldom needed, shown or not.
    More,
    /// Hosts by this PC's address.
    HostDirect,
    /// Whether hosting may open a port on the router (UPnP, NAT-PMP); off until the player says so.
    OpenPort,
    /// Whether what one player does for everybody reaches this one (`online::set_share_everything`).
    Share,
    /// What the host makes everybody's, before the session and in it: the wanted stars, their passers-by and traffic,
    /// their time and weather (in free roam: a story has the host's).
    Stars,
    Streets,
    World,
    /// Yes or no to what a friend holds out to this player, or calls them for; or the weapon at their feet.
    Accept,
    Refuse,
    /// Opens on who is there: this player beside the one with this number, and the others beside this player; as the F4
    /// menu's Together page.
    Friends,
    GoTo(u32),
    Bring,
    /// Gives up the connection being made.
    Cancel,
    /// Yes or no to the story the host plays, which joining alone is not.
    Story,
    /// The code (or address) to the clipboard.
    Invite,
    Say,
    /// The host starts a race, or stops it; what a guest sees of one.
    Race,
    RaceTold,
    /// What a guest sees of the shooting the host allows: whether they are in it ([`Row::Untouched`]).
    ShootTold,
    Leave,
    /// This player out of the shooting: nobody hurts them, nor they anybody.
    Untouched,
    /// What a session shows over the game (`crate::online_hud`): the names over the players, the
    /// card that lists them, the messages.
    Names,
    /// Whether the friends stand on the minimap, the map and the compass.
    Marks,
    /// When a friend has the title's own pin on the picture, seen through everything.
    Pin,
    Card,
    Messages,
}

impl Row {
    /// A row that is on or off ([`switch`]).
    pub(super) fn is_switch(self) -> bool {
        matches!(self, Row::Untouched) || self.default_on().is_some()
    }

    /// A row with a value: on or off, or one of a few ([`values`]).
    pub(super) fn has_values(self) -> bool {
        self.is_switch() || matches!(self, Row::Mode | Row::Players | Row::Story | Row::Pin)
    }

    /// A row that only tells something.
    pub(super) fn is_told(self) -> bool {
        matches!(self, Row::ShootTold | Row::RaceTold)
    }

    /// A row a click anywhere on it works; else only one on its button.
    pub(super) fn is_wide(self) -> bool {
        matches!(self, Row::More | Row::Friends | Row::Name)
    }

    /// What a switch is until the player says otherwise; none for one a session sets as it begins.
    pub(super) fn default_on(self) -> Option<bool> {
        match self {
            Row::Share | Row::Streets | Row::World | Row::Names | Row::Marks | Row::Card | Row::Messages => Some(true),
            Row::OpenPort | Row::Shoot | Row::Stars => Some(false),
            _ => None,
        }
    }
}

/// The pages of the tab: which one is shown goes with the session, but for the second.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Page {
    /// Join a friend, or create a session.
    #[default]
    Home,
    /// The session to create, opened from the first page.
    Create,
    Connecting,
    /// A guest whose host's mode is not known, or who has not said yes to its story.
    Door,
    Session,
}

/// Where the player is in the tab, kept with the menu's cursor (`super::look::Place`).
#[derive(Default)]
pub(super) struct Place {
    creating: bool,
    /// [`Row::More`] is open.
    more: bool,
    /// [`Row::Friends`] is.
    friends: bool,
    /// No was said to the host's story, and free roam goes on.
    no_story: bool,
    /// The row Enter was last pressed on to leave a page: the cursor's when the page is back.
    from: Option<Row>,
    /// The page and its rows at the last look ([`follow`]).
    page: Page,
    rows: Vec<Row>,
    /// When the page last changed, or the host's question came.
    since: Option<Instant>,
    #[cfg(test)]
    pretended: Option<tests::Pretended>,
}

/// What the rows depend on.
#[derive(Clone, Copy, Default)]
struct Now {
    on: bool,
    connecting: bool,
    host: bool,
    /// None at the door: the guest has not said yes to the story yet, or its host has not said.
    mode: Option<Mode>,
    /// The story the host plays and this player does not, for how many.
    offered: Option<u8>,
    invite: bool,
    shooting: bool,
    untouched: bool,
    racing: bool,
    /// What is everybody's: the streets, the time and the weather, the wanted stars; and whether tag is played.
    traffic: bool,
    world: bool,
    stars: bool,
    tagging: bool,
    /// The stories are not at the same mission.
    another_story: bool,
    /// The host's choice about the streets, whether anything comes of it or not ([`Row::Share`]).
    streets: bool,
    /// The mode chosen for a session of the player's own.
    chosen: Mode,
    /// Whether the story can be chosen, and said yes to (`LEONIDA_ONLINE_STORY=0`: not).
    story_open: bool,
    /// What is held out to this player.
    held: Option<HeldAs>,
    /// The others, by the engine's number of them.
    friends: [Option<u32>; FRIENDS],
}

/// So many of the others have a row to go to them.
const FRIENDS: usize = 8;

fn now(s: &State) -> Now {
    #[cfg(test)]
    if let Some(p) = &s.menu.look.online.pretended {
        return p.now;
    }
    let _ = s;
    let on = online::active();
    Now {
        on,
        connecting: online::connecting(),
        host: online::hosting(),
        mode: online::mode(),
        offered: online::story_offered(),
        invite: on && online::invite().is_some(),
        shooting: online::shooting(),
        untouched: online::untouched(),
        racing: online::racing(),
        traffic: online::traffic_shared(),
        world: online::world_shared(),
        stars: on && online::together::stars_shared(),
        tagging: on && online::together::tagging(),
        another_story: online::another_story(),
        streets: online::streets_chosen(),
        chosen: lock(&CHOSEN).mode,
        story_open: online::story_open(),
        held: online::together::held_as().filter(|_| on && online::without_menu()),
        friends: if on && online::without_menu() { numbers(&online::together::friends()) } else { [None; FRIENDS] },
    }
}

fn numbers(friends: &[(u32, String)]) -> [Option<u32>; FRIENDS] {
    std::array::from_fn(|i| friends.get(i).map(|f| f.0))
}

/// The others: the engine's number of each and the name.
fn friends(s: &State) -> Vec<(u32, String)> {
    #[cfg(test)]
    if let Some(p) = &s.menu.look.online.pretended {
        return (0..).zip(p.with.clone()).collect();
    }
    let _ = s;
    online::together::friends()
}

fn page(now: &Now, place: &Place) -> Page {
    match (now.connecting, now.on, now.mode) {
        (true, ..) => Page::Connecting,
        (_, true, None) => Page::Door,
        (_, true, Some(_)) => Page::Session,
        _ if place.creating => Page::Create,
        _ => Page::Home,
    }
}

/// What is held out to this player, in their words.
fn held(s: &State) -> String {
    #[cfg(test)]
    if s.menu.look.online.pretended.is_some() {
        return format("online.hud.gives", &[&"Alex", &"Pistolet"]);
    }
    let _ = s;
    online::together::held().unwrap_or_default()
}

/// The rows of the page shown: five at most until one is opened, and in a session one for the others
/// who are there, the invite and what is held out besides.
fn rows(now: &Now, place: &Place) -> Vec<Row> {
    let asked = now.offered.is_some() && now.story_open;
    let everybodys = |mode: Mode| {
        let world = (mode == Mode::Free).then_some(Row::World);
        [Row::Share, Row::Stars, Row::Streets].into_iter().chain(world)
    };
    let mut out = match page(now, place) {
        Page::Home => return vec![Row::Name, Row::Join, Row::New],
        Page::Connecting => return vec![Row::Cancel],
        // (No to the story is to leave.)
        Page::Door => return vec![if asked { Row::Story } else { Row::Leave }],
        Page::Create => {
            let mut out = vec![Row::Mode];
            // (A story has its own number of players.)
            out.extend((now.chosen == Mode::Free).then_some(Row::Players));
            out.extend([Row::Shoot, Row::HostCode, Row::More]);
            if place.more {
                out.extend(everybodys(now.chosen));
                out.extend([Row::HostDirect, Row::OpenPort]);
            }
            return out;
        }
        Page::Session => Vec::new(),
    };
    out.extend((asked && !place.no_story).then_some(Row::Story));
    out.extend(now.held.map(|_| Row::Accept));
    out.extend(now.held.filter(|held| *held != HeldAs::Ground).map(|_| Row::Refuse));
    out.extend(now.invite.then_some(Row::Invite));
    out.push(Row::Say);
    let mut friends = now.friends.into_iter().flatten().peekable();
    if friends.peek().is_some() {
        out.push(Row::Friends);
        if place.friends {
            out.extend(friends.map(Row::GoTo));
            out.push(Row::Bring);
        }
    }
    if now.host {
        out.extend([Row::Race, Row::Shoot]);
    } else {
        // Told only while there is something to tell.
        out.extend(now.racing.then_some(Row::RaceTold));
        out.extend(now.shooting.then_some(Row::ShootTold));
    }
    out.extend([Row::Leave, Row::More]);
    if place.more {
        out.push(Row::Untouched);
        if now.host {
            out.extend(everybodys(now.mode.unwrap_or_default()));
        } else {
            out.push(Row::Share);
        }
        out.extend([Row::Names, Row::Marks, Row::Pin, Row::Card, Row::Messages]);
    }
    out
}

/// The tab's rows; none with `LEONIDA_ONLINE=0`, and the tab is not there.
pub(super) fn shown_rows(s: &State) -> Vec<Row> {
    if online::enabled() { rows(&now(s), &s.menu.look.online) } else { Vec::new() }
}

/// Keeps the cursor on its row while the rows come and go by themselves (a session begins or ends,
/// a question comes): true when they did since the last look. A press or a click made before that is
/// not for the rows there are now.
pub(super) fn follow(s: &mut State) -> bool {
    if !online::enabled() {
        return false;
    }
    let is = now(s);
    let Some(tab) = super::look::tabs(s).iter().position(|tab| tab.name == TAB) else { return false };
    if s.menu.look.row.len() <= tab {
        s.menu.look.row.resize(tab + 1, 0);
    }
    let (at, place) = (s.menu.look.row[tab], &mut s.menu.look.online);
    if is.on {
        // (After it, the first page: on the way to another one.)
        place.creating = false;
        place.from = place.from.map(|row| if row == Row::HostCode { Row::New } else { row });
    }
    place.no_story &= is.on && is.offered.is_some();
    let page = page(&is, place);
    let turned = page != place.page;
    if turned {
        (place.more, place.friends) = (false, false);
    }
    let rows = rows(&is, place);
    let first = place.rows.is_empty();
    if !first && !turned && rows == place.rows {
        return false;
    }
    // Its own row where it is still there; on a page just turned, the one that page was left from.
    let was = if turned { place.from } else { place.rows.get(at).copied() };
    let kept = at.min(rows.len() - 1);
    let to = match rows.iter().position(|row| Some(*row) == was) {
        _ if first && !turned => kept,
        Some(to) => to,
        None if turned => 0,
        None => kept,
    };
    let another = place.rows.get(at) != rows.get(to);
    let asked = rows.contains(&Row::Story) && !place.rows.contains(&Row::Story);
    (place.page, place.rows) = (page, rows);
    s.menu.look.row[tab] = to;
    if turned || asked {
        place.since = Some(Instant::now());
    }
    if turned {
        stop_typing();
    }
    if s.menu.look.tab == tab && !first {
        // What the mouse lit is another row now, and so may be the one a value was chosen for.
        s.menu.look.hover = None;
        s.menu.look.choosing = s.menu.look.choosing.filter(|_| !turned && !another);
    }
    !first
}

/// The least time a page is shown before Enter or a click does something on it: the second half of
/// a double click on what opened it is not one.
const TURNED: Duration = Duration::from_millis(350);
/// The same for a yes to the host's story, a text to be read.
const READ: Duration = Duration::from_millis(700);

/// Whether the page was turned less than [`TURNED`] ago.
pub(super) fn just_turned(s: &State) -> bool {
    shown_for(s) < TURNED
}

fn shown_for(s: &State) -> Duration {
    s.menu.look.online.since.map_or(Duration::MAX, |at| at.elapsed())
}

/// Whether back goes to the tab's first page rather than out of the menu.
pub(super) fn can_go_back(s: &State) -> bool {
    page(&now(s), &s.menu.look.online) == Page::Create
}

/// Back to the first page; false where there is none to go back to.
pub(super) fn back(s: &mut State) -> bool {
    if !can_go_back(s) {
        return false;
    }
    let place = &mut s.menu.look.online;
    (place.creating, place.from) = (false, Some(Row::New));
    follow(s);
    true
}

/// The line over the page: what the page is or how the session stands, a sentence, and whether
/// that is something that just happened.
pub(super) fn heading(s: &State) -> (String, String, bool) {
    let is = now(s);
    let page = page(&is, &s.menu.look.online);
    let session = matches!(page, Page::Door | Page::Session);
    let title = match (page, is.offered) {
        (Page::Home, _) => t("online.home.title").to_owned(),
        (Page::Create, _) => t("online.new.label").to_owned(),
        (Page::Connecting, _) => t("online.status.connecting").to_owned(),
        (Page::Door, Some(n)) => format("online.story.asked", &[&Mode::Story(n).text()]),
        _ => status(s),
    };
    let said = said(s, session);
    if !said.is_empty() {
        return (title, said, true);
    }
    let text = match page {
        Page::Home => t("online.home.text").to_owned(),
        Page::Create => t("online.create.text").to_owned(),
        Page::Connecting if online::giving_up() => t("online.cancel.text").to_owned(),
        Page::Connecting => t("online.connecting.text").to_owned(),
        Page::Door if is.offered.is_some() => t("online.story.until").to_owned(),
        Page::Door => String::new(),
        // The story the host plays while none can be played here, then who is there.
        Page::Session => match is.offered.filter(|_| !is.story_open) {
            Some(n) => format("online.story.beside", &[&Mode::Story(n).text()]),
            None => {
                let names = with(s);
                if is.another_story {
                    // (Who is there is on the card's rows and over the players' heads; this is said nowhere else.)
                    t("online.other_story").to_owned()
                } else if !names.is_empty() {
                    format("online.with", &[&names.join(", ")])
                } else if is.host && !is.invite {
                    // (A host always has one, but once the relay that knows the code is gone.)
                    t("online.relay.gone").to_owned()
                } else if is.host {
                    t("online.alone.text").to_owned()
                } else {
                    String::new()
                }
            }
        },
    };
    (title, text, false)
}

/// What is on in the session, for a host and a guest alike, whatever row is picked: the mode, the host's choices and
/// what comes of them, then this player's own. None out of a session.
pub(super) fn active(s: &State) -> Option<Aside> {
    let is = now(s);
    if page(&is, &s.menu.look.online) != Page::Session {
        return None;
    }
    let fact = |key: &str, on: bool| {
        let value = if on { "menu.choice.on" } else { "menu.choice.off" };
        (t(key).to_owned(), t(value).to_owned(), on)
    };
    let mode = is.mode.map_or(String::new(), Mode::text);
    let mut facts = vec![
        // Free roam or the story, which the line over the page says among other things.
        (t("online.mode.label").to_owned(), mode, true),
        fact("online.shoot.label", is.shooting && !is.untouched),
        fact("online.active.traffic", is.traffic),
        fact("online.active.world", is.world),
        fact("online.active.stars", is.stars),
        fact("online.share.label", switch(s, Row::Share)),
    ];
    // Told only where it is not so.
    facts.extend(is.another_story.then(|| fact("online.active.story", false)));
    // Told only while it is played.
    facts.extend(is.racing.then(|| fact("online.race.label", true)));
    facts.extend(is.tagging.then(|| fact("online.active.tag", true)));
    Some(Aside { title: t("online.active.title").to_owned(), facts })
}

fn status(s: &State) -> String {
    #[cfg(test)]
    if let Some(p) = &s.menu.look.online.pretended {
        return p.status.clone();
    }
    let _ = s;
    online::status()
}

/// How long the last thing told stays over the page in a session, where who is there stands.
const SAID_FOR: Duration = Duration::from_secs(15);

/// The last thing to tell the player, until the next one; in a session for a while.
fn said(s: &State, session: bool) -> String {
    #[cfg(test)]
    if s.menu.look.online.pretended.is_some() {
        return String::new();
    }
    let _ = s;
    online::note_within(if session { SAID_FOR } else { Duration::MAX })
}

/// The other players' names.
fn with(s: &State) -> Vec<String> {
    #[cfg(test)]
    if let Some(p) = &s.menu.look.online.pretended {
        return p.with.clone();
    }
    let _ = s;
    online::players().into_iter().map(|p| p.name).collect()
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
        stars: c.stars,
        streets: c.streets,
        world: c.world,
    }
}

/// The values of a row that has some and is no switch: their names, the one it has and its
/// default. The host's question has no answer yet, and no default one.
pub(super) fn values(s: &State, row: Row) -> (Vec<String>, usize, Option<usize>) {
    match row {
        Row::Mode => {
            let now = lock(&CHOSEN).mode;
            let at = Mode::ALL.iter().position(|m| *m == now).unwrap_or(0);
            (Mode::ALL.iter().map(|m| m.text()).collect(), at, Some(0))
        }
        Row::Players => {
            let all: Vec<u8> = (PLAYERS_LEAST..=PLAYERS_MOST).collect();
            let now = config(&s.path).players;
            let at = all.iter().position(|n| *n == now).unwrap_or(all.len() - 1);
            (all.iter().map(u8::to_string).collect(), at, Some(all.len() - 1))
        }
        Row::Story => (vec![t("look.reset.yes").to_owned(), t("look.reset.no").to_owned()], 2, None),
        Row::Pin => {
            let now = config(&s.path).pin;
            let at = FriendPin::ALL.iter().position(|p| *p == now).unwrap_or(0);
            (PINS.map(|key| t(key).to_owned()).to_vec(), at, Some(0))
        }
        _ => (Vec::new(), 0, None),
    }
}

/// The words of [`FriendPin::ALL`].
const PINS: [&str; 3] = ["online.pin.never", "online.pin.far", "online.pin.always"];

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
                follow(s);
            } else {
                s.menu.note = Some(t("online.mode.closed").to_owned());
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
        Row::Pin => {
            let Some(&pin) = FriendPin::ALL.get(to) else { return };
            let to = Config { pin, ..config(&s.path) };
            s.menu.note = set_config(&s.path, to).err().map(|e| e.to_string());
        }
        // A yes is for a question that was there to be read.
        Row::Story if shown_for(s) < READ => {}
        Row::Story if to == 0 => {
            s.menu.note = (!online::accept_story()).then(|| t("online.err.no_story").to_owned());
        }
        Row::Story if now(s).mode.is_none() => run(s, Row::Leave),
        Row::Story => {
            s.menu.look.online.no_story = true;
            follow(s);
        }
        _ => {}
    }
}

/// The row's texts in the locales are `online.<this>.label` and `.about`.
fn key(row: Row) -> &'static str {
    match row {
        Row::Name => "name",
        Row::Join => "join",
        Row::New => "new",
        Row::Mode => "mode",
        Row::Players => "most_players",
        Row::Shoot => "shoot",
        Row::HostCode => "host_code",
        Row::More => "more",
        Row::HostDirect => "host_direct",
        Row::OpenPort => "open_port",
        Row::Share => "share",
        Row::Stars => "stars",
        Row::Streets => "traffic",
        Row::World => "world",
        Row::Accept => "accept",
        Row::Refuse => "refuse",
        Row::Friends => "friends",
        Row::GoTo(_) => "goto",
        Row::Bring => "bring",
        Row::Cancel => "cancel",
        Row::Story => "story",
        Row::Invite => "invite",
        Row::Say => "say",
        Row::Race => "race",
        Row::RaceTold => "race_told",
        Row::ShootTold => "shoot_told",
        Row::Leave => "leave",
        Row::Untouched => "untouched",
        Row::Names => "names",
        Row::Marks => "marks",
        Row::Pin => "pin",
        Row::Card => "card",
        Row::Messages => "messages",
    }
}

/// The row's name.
pub(super) fn label(s: &State, row: Row) -> String {
    match row {
        Row::Story => format("online.story.label", &[&Mode::Story(now(s).offered.unwrap_or(2)).text()]),
        // The same thing, whoever decides.
        Row::RaceTold => t("online.race.label").to_owned(),
        Row::ShootTold => t("online.shoot.label").to_owned(),
        Row::Accept if now(s).held == Some(HeldAs::Ground) => format("online.ground.label", &[&held(s)]),
        Row::Accept => held(s),
        Row::GoTo(id) => {
            let name = friends(s).into_iter().find(|f| f.0 == id).map_or_else(|| "?".to_owned(), |f| f.1);
            format("online.goto.label", &[&name])
        }
        // In the words of the card that tells everybody ([`active`]).
        Row::Stars | Row::Streets | Row::World => t(&format!("online.active.{}", key(row))).to_owned(),
        _ => t(&format!("online.{}.label", key(row))).to_owned(),
    }
}

/// The text typed on `row`, while one is.
fn being_typed(row: Row) -> Option<String> {
    let hidden = row == Row::Join && online::filmed();
    lock(&TYPING).as_ref().filter(|typed| typed.row == row).map(|typed| {
        format!("{}_", if hidden { "*".repeat(typed.text.chars().count()) } else { typed.text.clone() })
    })
}

/// What stands at the right of a row: what it says, or what its button does.
pub(super) fn shown(s: &State, row: Row) -> String {
    if let Some(text) = being_typed(row) {
        return text;
    }
    let word = match row {
        Row::Name => return config(&s.path).name,
        Row::Join => "online.do.join",
        Row::New | Row::HostCode => "online.do.create",
        Row::HostDirect => "online.do.host",
        Row::Cancel => "online.do.cancel",
        Row::Invite => "online.do.invite",
        Row::Say => "online.do.write",
        Row::Accept if now(s).held == Some(HeldAs::Call) => "online.do.go",
        Row::Accept => "online.do.take",
        Row::Refuse => "online.do.refuse",
        Row::GoTo(_) => "online.do.go",
        Row::Bring => "online.do.bring",
        Row::Race if now(s).racing => "online.do.stop",
        Row::Race => "online.do.start",
        Row::RaceTold => "online.race.on",
        Row::ShootTold if now(s).untouched => "online.shoot_told.out",
        Row::ShootTold => "menu.choice.on",
        Row::Leave => "online.do.leave",
        _ => return String::new(),
    };
    t(word).to_owned()
}

pub(super) fn control(s: &State, row: Row) -> Control {
    match row {
        _ if row.is_told() => Control::Info,
        Row::Name => Control::Text,
        Row::Mode | Row::Story | Row::Pin => Control::Choice,
        Row::Players => Control::Slider,
        Row::More => Control::Fold { open: s.menu.look.online.more },
        Row::Friends => Control::Fold { open: s.menu.look.online.friends },
        Row::New | Row::HostCode => Control::Main,
        _ if row.is_switch() => Control::Switch,
        _ if being_typed(row).is_some() => Control::Text,
        _ => Control::Button,
    }
}

/// What the row does: a sentence, two at most.
pub(super) fn about(s: &State, row: Row) -> String {
    let is = now(s);
    let key = match row {
        Row::HostDirect => return format("online.host_direct.about", &[&config(&s.path).port]),
        Row::Mode if is.chosen != Mode::Free => "online.mode.about_story",
        Row::Story if is.mode.is_some() => "online.story.about_beside",
        Row::Accept if is.held == Some(HeldAs::Call) => "online.goto.about",
        Row::Accept if is.held == Some(HeldAs::Ground) => "online.ground.about",
        _ => return super::menu::naming_trainer(t(&format!("online.{}.about", key(row)))),
    };
    t(key).to_owned()
}

/// The most lines of the chat beside its row.
const LINES: usize = 6;

/// What the card beside the list says under a row's help, a line at most but for the chat: what
/// connecting shows of the player, on the page that leads to it.
pub(super) fn notes(s: &State, row: Row) -> Vec<(String, Tone)> {
    let is = now(s);
    match (page(&is, &s.menu.look.online), row) {
        // (There is no way to the page that creates a session but by this one.)
        (Page::Home, _) => vec![(t("online.warning").to_owned(), Tone::Warn)],
        (Page::Session, Row::Say) => {
            let all = chat(s);
            let from = all.len().saturating_sub(LINES);
            all.into_iter().skip(from).map(|line| (line.replace('\t', " "), Tone::Info)).collect()
        }
        // (Where the cursor is when a session begins.)
        (Page::Session, Row::Invite) => online::left_out().into_iter().map(|said| (said, Tone::Warn)).collect(),
        _ => Vec::new(),
    }
}

fn chat(s: &State) -> Vec<String> {
    #[cfg(test)]
    if let Some(p) = &s.menu.look.online.pretended {
        return p.chat.clone();
    }
    let _ = s;
    online::chat()
}

/// Whether a switch ([`Row::is_switch`]) is on.
pub(super) fn switch(s: &State, row: Row) -> bool {
    let c = config(&s.path);
    let is = now(s);
    match row {
        Row::OpenPort => c.open_port,
        Row::Share => c.share,
        // In a session as it is there: the F4 menu's page changes the stars too, and who became the host has their own.
        Row::Stars => if is.on { is.stars } else { c.stars },
        Row::Streets => if is.on { is.streets } else { c.streets },
        Row::World => if is.on { is.world } else { c.world },
        Row::Names => c.screen.names,
        Row::Marks => c.marks,
        Row::Card => c.screen.card,
        Row::Messages => c.screen.messages,
        Row::Shoot if is.on => is.shooting,
        Row::Shoot => lock(&CHOSEN).shoot,
        Row::Untouched => is.untouched,
        _ => false,
    }
}

pub(super) fn set_switch(s: &mut State, row: Row, on: bool) {
    let mut to = config(&s.path);
    match row {
        Row::OpenPort => to.open_port = on,
        Row::Share => {
            to.share = on;
            online::set_share_everything(on);
        }
        Row::Stars | Row::Streets | Row::World => make_everybodys(&mut to, row, on),
        Row::Names => to.screen.names = on,
        Row::Marks => to.marks = on,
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

/// One of the three things a host makes everybody's or not: for the sessions to come, and at once in theirs.
fn make_everybodys(to: &mut Config, row: Row, on: bool) {
    match row {
        Row::Stars => {
            to.stars = on;
            online::together::share_stars(on);
        }
        Row::Streets => {
            to.streets = on;
            online::set_streets(on);
        }
        Row::World => {
            to.world = on;
            online::set_world(on);
        }
        _ => {}
    }
}

/// Everything the tab sets back to its default, whichever page is shown and folded or not: the
/// session to create, the router's port, what is everybody's and what is shown over the game; in a session
/// no shooting. The name stays, and so does who is out of the shooting: it is each player's own
/// protection.
pub(super) fn reset(s: &mut State) {
    *lock(&CHOSEN) = Chosen { mode: Mode::Free, shoot: false };
    online::set_shooting(false);
    let to = config(&s.path).back_to_default();
    online::set_share_everything(to.share);
    online::together::share_stars(to.stars);
    online::set_streets(to.streets);
    online::set_world(to.world);
    s.menu.note = set_config(&s.path, to).err().map(|e| e.to_string());
    follow(s);
}

/// Hosts or joins, with what the tab says of it.
fn go(s: &State, ask: Ask) -> Option<String> {
    let c = config(&s.path);
    online::allow_port_mapping(c.open_port);
    online::set_share_everything(c.share);
    online::go(&s.path, ask, &c.name, rules(&c)).err()
}

/// Enter on a row.
pub(super) fn run(s: &mut State, row: Row) {
    s.menu.note = match row {
        Row::Name => type_on(row, config(&s.path).name),
        // What was copied, when it is a code or an address.
        Row::Join => type_on(
            row,
            online::clipboard()
                .and_then(|text| online::join_text(&text))
                .unwrap_or_default(),
        ),
        Row::Say => type_on(row, String::new()),
        Row::New => {
            let place = &mut s.menu.look.online;
            (place.creating, place.from) = (true, Some(row));
            None
        }
        Row::More | Row::Friends => {
            let place = &s.menu.look.online;
            let open = if row == Row::More { place.more } else { place.friends };
            unfold(s, row, !open);
            None
        }
        Row::Race => {
            online::race(!now(s).racing);
            None
        }
        Row::Accept | Row::Refuse => {
            online::together::answer(row == Row::Accept);
            None
        }
        Row::GoTo(id) => {
            online::together::go_to(id);
            None
        }
        Row::Bring => {
            online::together::bring();
            None
        }
        Row::HostCode | Row::HostDirect => {
            // (The cursor's place again if it fails; "More options" is closed then.)
            s.menu.look.online.from = Some(Row::HostCode);
            let direct = Ask::HostDirect(config(&s.path).port);
            go(s, if row == Row::HostCode { Ask::HostCode } else { direct })
        }
        Row::Invite => Some(match online::invite() {
            Some(text) if online::copy(&text) => format("online.done.copied", &[&online::on_screen(&text)]),
            _ => t("online.err.copy").to_owned(),
        }),
        Row::Cancel => {
            online::leave();
            None
        }
        Row::Leave => {
            online::leave();
            Some(t("online.done.left").to_owned())
        }
        // Told, or values set like the menu's others ([`set_switch`], [`set_value`]).
        _ => None,
    };
    follow(s);
}

/// "More options" opened or closed, or who is there.
pub(super) fn unfold(s: &mut State, row: Row, open: bool) {
    let place = &mut s.menu.look.online;
    *if row == Row::More { &mut place.more } else { &mut place.friends } = open;
    follow(s);
}

/// The session as the tab's rows would, for a test that has no keyboard (the game actions' `online`): `host`
/// (a room code), `host:<port>` (by this PC's address), `join:<invitation>`, `invite` (copies the session's: nothing
/// of it is in the answer, which goes into a log), `leave`, `status`; before
/// hosting `mode:free`, `mode:2` or `mode:4` (the story, where it is open); `shoot:0` or `1`, `untouched:0` or `1`,
/// `stars:`, `traffic:` or `world:` and `0` or `1`,
/// `race:1` or `0`, `point:<x>,<y>`, where the next race ends in place of the point on the map, and `story:yes`, a
/// guest's yes to the host's story. With the tab's own name and its choice about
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
        None if what == "invite" => {
            let copied = online::invite().is_some_and(|text| online::copy(&text));
            return if copied { Ok("copied".to_owned()) } else { Err(t("online.err.copy").to_owned()) };
        }
        Some(("mode", n)) => {
            let mode = n.parse().map_or(Mode::Free, Mode::Story);
            if !Mode::ALL.contains(&mode) || !mode.can_be_chosen() {
                return Err(t("online.mode.closed").to_owned());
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
        Some((what @ ("stars" | "traffic" | "world"), n)) => {
            let row = [Row::Stars, Row::Streets, Row::World].into_iter().find(|row| key(*row) == what);
            let mut to = c.clone();
            make_everybodys(&mut to, row.unwrap_or(Row::Stars), n == "1");
            set_config(&path, to).map_err(|e| e.to_string())?;
            None
        }
        Some(("race", n)) => {
            online::race(n == "1");
            None
        }
        Some(("point", at)) => {
            let to = at.split_once(',').and_then(|(x, y)| Some([x.trim().parse().ok()?, y.trim().parse().ok()?]));
            if !to.is_some_and(online::race_point) {
                return Err(format!("{at} is not a place: point:<x>,<y>, in metres"));
            }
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
        Some(("join", to)) => Some(Ask::Join(online::join_text(to).ok_or_else(|| not_one(to))?)),
        _ => {
            // (Without the rest of the line: it may be an invitation.)
            let what = what.split(':').next().unwrap_or_default();
            return Err(format!(
                "{what}: not host, host:<port>, join:<invitation>, invite, leave, status, mode:<free, 2 or 4>, \
                 shoot:<0 or 1>, untouched:<0 or 1>, stars:<0 or 1>, traffic:<0 or 1>, world:<0 or 1>, race:<0 or 1>, \
                 point:<x>,<y> or story:yes"
            ));
        }
    };
    if let Some(ask) = ask {
        online::allow_port_mapping(c.open_port);
        online::set_share_everything(c.share);
        online::go(&path, ask, &c.name, rules(&c))?;
    }
    Ok(format!("{} | {}", online::for_log(), online::note()))
}

/// What is said of a text that is no invitation.
fn not_one(text: &str) -> String {
    t(if online::is_cut(text) { "online.err.invite_short" } else { "online.err.join_text" }).to_owned()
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
                s.menu.look.online.from = Some(row);
                go(s, Ask::Join(text))
            }
            None => Some(not_one(text)),
        },
        Row::Say if !text.trim().is_empty() && !online::say(text) => {
            Some(t("online.err.not_said").to_owned())
        }
        _ => None,
    };
    follow(s);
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
    mouse::shown_binding("online_chat").filter(|key| key != "none")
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
/// AltGr is the left Ctrl with this one, and types: it is no Ctrl.
const RIGHT_ALT: u8 = 0xA5;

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
        let ctrl = keys.iter().any(|k| CTRL.contains(k)) && !keys.contains(&RIGHT_ALT);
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

/// `online.ini`.
#[derive(Clone, Debug, PartialEq)]
struct Config {
    name: String,
    port: u16,
    /// `upnp = 1`: hosting may open a port on the router. Off unless the file says `1`.
    open_port: bool,
    /// `players`: the most in a session of the player's own.
    players: u8,
    /// `share`: what one player does for everybody reaches this one. On unless the file says `0`.
    share: bool,
    /// `stars`, `traffic`, `world`: what a session of the player's own makes everybody's. The stars only if the file
    /// says `1`, the others unless it says `0`.
    stars: bool,
    streets: bool,
    world: bool,
    /// `names`, `card`, `messages`: what a session shows over the game. On unless the file says `0`.
    screen: online_hud::Screen,
    /// `marks`: whether the friends stand on the maps and the compass. On unless the file says `0`.
    marks: bool,
    /// `pin`: when a friend has a pin on the picture; `0` never, `1` when far, `2` always.
    pin: FriendPin,
}

impl Config {
    /// Everything at its default but who the player is and the port, which has no row.
    fn back_to_default(self) -> Config {
        Config { name: self.name, port: self.port, ..parse("") }
    }
}

/// `name = ...`, `port = ...`, `upnp = ...` and what is shown over the game; anything else, or a
/// value that is none, is as if not there.
fn parse(text: &str) -> Config {
    let mut c = Config {
        name: "Player".to_owned(),
        port: online::PORT,
        open_port: false,
        players: PLAYERS_MOST,
        share: true,
        stars: false,
        streets: true,
        world: true,
        screen: online_hud::Screen::default(),
        marks: true,
        pin: FriendPin::default(),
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
            // More than the most is the most.
            "players" => {
                let read = value.trim().parse::<u64>().ok().filter(|n| *n >= PLAYERS_LEAST.into());
                c.players = read.map_or(c.players, |n| n.min(PLAYERS_MOST.into()) as u8);
            }
            "share" => c.share = value.trim() != "0",
            "stars" => c.stars = value.trim() == "1",
            "traffic" => c.streets = value.trim() != "0",
            "world" => c.world = value.trim() != "0",
            "names" => c.screen.names = value.trim() != "0",
            "card" => c.screen.card = value.trim() != "0",
            "messages" => c.screen.messages = value.trim() != "0",
            "marks" => c.marks = value.trim() != "0",
            "pin" => {
                let read = value.trim().parse::<usize>().ok().and_then(|n| FriendPin::ALL.get(n));
                c.pin = read.copied().unwrap_or_default();
            }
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
        online::set_friends_marked(c.marks);
        online::set_friend_pin(c.pin);
        c
    };
    lock(&CONFIG).get_or_insert_with(read).clone()
}

fn set_config(settings: &Path, to: Config) -> std::io::Result<()> {
    let text = written(&to);
    online_hud::set_screen(to.screen);
    online::set_friends_marked(to.marks);
    online::set_friend_pin(to.pin);
    *lock(&CONFIG) = Some(to);
    super::save(&settings.with_file_name("online.ini"), &text)
}

fn written(c: &Config) -> String {
    format!(
        "name = {}\nport = {}\nupnp = {}\nplayers = {}\nshare = {}\nstars = {}\ntraffic = {}\nworld = {}\n\
         names = {}\ncard = {}\nmessages = {}\nmarks = {}\npin = {}\n",
        c.name,
        c.port,
        u8::from(c.open_port),
        c.players,
        u8::from(c.share),
        u8::from(c.stars),
        u8::from(c.streets),
        u8::from(c.world),
        u8::from(c.screen.names),
        u8::from(c.screen.card),
        u8::from(c.screen.messages),
        u8::from(c.marks),
        c.pin as u8,
    )
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A session for the tests and the pictures of the tab, in place of the real one ([`Place`]).
    #[derive(Clone, Default)]
    pub(in crate::settings) struct Pretended {
        pub(super) now: Now,
        pub(super) status: String,
        pub(super) with: Vec<String>,
        pub(super) chat: Vec<String>,
    }

    fn free() -> Now {
        Now { on: true, mode: Some(Mode::Free), ..Now::default() }
    }

    /// With the two others [`put`] has there.
    fn with_two(now: Now) -> Now {
        Now { friends: numbers(&[(0, String::new()), (1, String::new())]), ..now }
    }

    fn host() -> Now {
        Now { host: true, invite: true, traffic: true, streets: true, world: true, ..free() }
    }

    fn guest() -> Now {
        Now { invite: true, untouched: true, traffic: true, world: true, ..free() }
    }

    /// The tab as a session (or none) leaves it, the cursor on `row`.
    fn put(s: &mut State, now: Now, row: Row) {
        let line = |parts: &[String]| parts.join(" \u{b7} ");
        let status = line(&[
            format("online.status.players", &[&3]),
            now.mode.map_or(String::new(), Mode::text),
            format("online.status.code", &[&"K7M-9P2-4HTQ-XB7P"]),
        ]);
        s.menu.look.online.pretended = Some(Pretended {
            now,
            status,
            with: vec!["Alex".to_owned(), "Sam".to_owned()],
            chat: vec!["Alex: on y va ?".to_owned(), "Sam: j\u{2019}arrive".to_owned()],
        });
        follow(s);
        on(s, row);
        s.menu.look.online.since = None;
        s.menu.note = None;
    }

    /// The first page, or a guest's session, for the clicks of `super::cards`.
    pub(in crate::settings) fn before_a_session(s: &mut State) {
        put(s, Now::default(), Row::Name);
    }

    pub(in crate::settings) fn as_a_guest(s: &mut State) {
        put(s, guest(), Row::Say);
    }

    /// As if the page shown had been there for a while.
    pub(in crate::settings) fn a_while_later(s: &mut State) {
        s.menu.look.online.since = None;
    }

    /// The tab shown, the cursor on `row`.
    fn on(s: &mut State, row: Row) {
        let tab = super::super::look::tabs(s).iter().position(|tab| tab.name == TAB).expect("the tab");
        let at = shown_rows(s).iter().position(|r| *r == row).unwrap_or_else(|| panic!("no {row:?}"));
        super::super::look::select(s, tab, at);
    }

    /// The tab in each state, for `super::cards`' previews: `shot` with a name for the picture.
    pub(in crate::settings) fn in_each_state(s: &mut State, mut shot: impl FnMut(&State, &str)) {
        let off = Now::default();
        put(s, off, Row::New);
        shot(s, "accueil");
        s.menu.look.online.creating = true;
        put(s, off, Row::HostCode);
        shot(s, "creer");
        on(s, Row::Mode);
        shot(s, "creer-mode");
        s.menu.look.online.more = true;
        put(s, off, Row::Share);
        shot(s, "creer-plus");
        on(s, Row::HostDirect);
        shot(s, "creer-direct");
        put(s, host(), Row::Invite);
        shot(s, "hote");
        put(s, Now { mode: Some(Mode::Story(2)), ..host() }, Row::Invite);
        shot(s, "hote-histoire");
        s.menu.look.online.more = true;
        put(s, with_two(host()), Row::Race);
        shot(s, "hote-plus");
        (s.menu.look.online.more, s.menu.look.online.friends) = (false, true);
        put(s, with_two(host()), Row::GoTo(0));
        shot(s, "hote-amis");
        s.menu.look.online.friends = false;
        put(s, Now { held: Some(HeldAs::Gift), ..with_two(guest()) }, Row::Accept);
        shot(s, "invite-cadeau");
        put(s, guest(), Row::Say);
        shot(s, "invite");
        put(s, Now { shooting: true, untouched: false, racing: true, ..guest() }, Row::ShootTold);
        shot(s, "invite-course");
        put(s, Now { another_story: true, ..guest() }, Row::Say);
        shot(s, "invite-autre-histoire");
        let door = Now { mode: None, offered: Some(2), story_open: true, ..guest() };
        put(s, door, Row::Story);
        shot(s, "invite-histoire");
        put(s, Now { connecting: true, ..off }, Row::Cancel);
        shot(s, "connexion");
        s.menu.look.online.pretended = None;
        follow(s);
    }

    #[test]
    fn what_is_on_is_said_in_a_session_alone_to_host_and_guest() {
        let mut s = super::super::cards::tests::state(None);
        // After the mode, which is always told.
        let on = |s: &State| -> Vec<bool> { active(s).expect("a session").facts[1..].iter().map(|f| f.2).collect() };
        let mode = |s: &State| active(s).expect("a session").facts[0].1.clone();
        put(&mut s, Now::default(), Row::New);
        assert_eq!(active(&s), None, "no session");
        put(&mut s, host(), Row::Invite);
        assert_eq!(mode(&s), Mode::Free.text());
        put(&mut s, Now { mode: Some(Mode::Story(2)), ..host() }, Row::Invite);
        assert_eq!(mode(&s), Mode::Story(2).text());
        put(&mut s, host(), Row::Invite);
        assert_eq!(on(&s), [false, true, true, false, true]);
        // Shooting that this player stays out of is not on for them.
        put(&mut s, Now { shooting: true, ..guest() }, Row::Say);
        assert_eq!(on(&s), [false, true, true, false, true]);
        put(&mut s, Now { shooting: true, untouched: false, traffic: false, racing: true, tagging: true, ..guest() }, Row::Say);
        assert_eq!(on(&s), [true, false, true, false, true, true, true]);
        // Two stories that are not at one mission: said over the page and on the card, and not else.
        let line = t("online.active.story");
        let told = |s: &State| active(s).expect("a session").facts.iter().any(|f| f.0 == line && !f.2);
        for who in [host(), guest()] {
            put(&mut s, who, Row::Say);
            assert!(!told(&s) && heading(&s).1 != t("online.other_story"));
            put(&mut s, Now { another_story: true, ..who }, Row::Say);
            assert!(told(&s) && heading(&s).1 == t("online.other_story"));
        }
        s.menu.look.online.pretended = None;
    }

    /// Each line of the card that is the host's to say has its switch, in the same words: before the session as it is to
    /// be, in it as it is; and a guest has none.
    #[test]
    fn the_host_has_a_switch_for_what_the_card_says_is_everybodys() {
        let mut s = state();
        s.menu.look.online.creating = true;
        put(&mut s, Now::default(), Row::HostCode);
        s.menu.look.online.more = true;
        follow(&mut s);
        for (row, first) in [(Row::Stars, false), (Row::Streets, true), (Row::World, true)] {
            assert!(shown_rows(&s).contains(&row), "{row:?}");
            assert_eq!((switch(&s, row), row.default_on()), (first, Some(first)), "{row:?}");
            set_switch(&mut s, row, !first);
            assert_eq!(switch(&s, row), !first, "{row:?}");
        }
        let (c, rules) = (config(&s.path), rules(&config(&s.path)));
        assert_eq!((c.stars, c.streets, c.world), (true, false, false));
        assert_eq!((rules.stars, rules.streets, rules.world), (true, false, false));
        let _ = set_config(&s.path, config(&s.path).back_to_default());
        assert!(!switch(&s, Row::Stars) && switch(&s, Row::Streets) && switch(&s, Row::World));
        // A friend's pin on the picture is chosen, kept and told to the engine; (here, as `online.ini` is one for all tests).
        assert_eq!((values(&s, Row::Pin).1, values(&s, Row::Pin).2), (0, Some(0)));
        for (to, pin) in FriendPin::ALL.into_iter().enumerate().rev() {
            set_value(&mut s, Row::Pin, to);
            assert_eq!((values(&s, Row::Pin).1, leonida_coop::hook::friend_pin()), (to, pin));
        }
        set_value(&mut s, Row::Pin, 9);
        assert_eq!(leonida_coop::hook::friend_pin(), FriendPin::Never);
        // In the session what counts is how it is there, whoever changed it.
        put(&mut s, Now { stars: true, streets: false, world: false, ..host() }, Row::Invite);
        s.menu.look.online.more = true;
        follow(&mut s);
        assert!(switch(&s, Row::Stars) && !switch(&s, Row::Streets) && !switch(&s, Row::World));
        let told: Vec<String> = active(&s).expect("a session").facts.into_iter().map(|f| f.0).collect();
        for row in [Row::Shoot, Row::Streets, Row::World, Row::Stars, Row::Share] {
            assert!(shown_rows(&s).contains(&row) && told.contains(&label(&s, row)), "{row:?}: {told:?}");
        }
        put(&mut s, guest(), Row::Say);
        s.menu.look.online.more = true;
        follow(&mut s);
        assert!(!shown_rows(&s).iter().any(|r| matches!(r, Row::Stars | Row::Streets | Row::World)));
        s.menu.look.online.pretended = None;
    }

    #[test]
    fn the_file_gives_the_name_and_port_and_the_defaults_otherwise() {
        let c = |name: &str, port| Config {
            name: name.to_owned(),
            port,
            open_port: false,
            players: PLAYERS_MOST,
            share: true,
            stars: false,
            streets: true,
            world: true,
            screen: online_hud::Screen::default(),
            marks: true,
            pin: FriendPin::Never,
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
        for more in ["9", "16", "300"] {
            assert_eq!(players(&format!("players = 4\nplayers = {more}")), PLAYERS_MOST, "{more}");
        }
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
        assert!(parse("").share && parse("share = 1").share && !parse("share = 0").share);
        let everybodys = |text: &str| {
            let c = parse(text);
            (c.stars, c.streets, c.world)
        };
        assert_eq!(everybodys(""), (false, true, true), "files from before have none of them");
        assert_eq!(everybodys("stars = 1\ntraffic = 0\nworld=0"), (true, false, false));
        assert_eq!(everybodys("stars = yes\ntraffic = yes\nworld = x"), (false, true, true));
        // The title's pin on a friend is off unless the file says when.
        let pin = |text: &str| parse(text).pin;
        assert_eq!((pin("pin = 1"), pin("pin=2 ")), (FriendPin::Far, FriendPin::Always));
        for text in ["", "pin = 0", "pin = 3", "pin = x", "pin = -1"] {
            assert_eq!(pin(text), FriendPin::Never, "{text}");
        }
        assert!(parse("").marks && parse("marks = 1").marks && !parse("marks = 0").marks, "friends are on the maps unless the file says not");
        let hosts = "stars = 1\ntraffic = 0\nworld = 0";
        for text in ["", "pin = 1", "pin = 2\nnames = 0", "names = 0", "marks = 0\npin = 1", "share = 0", hosts, "card = 0\nupnp = 1\nplayers = 3", "messages = 0\nname = Dave\nport = 9000"] {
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

    /// The rows with "More options" closed, then open.
    fn both(now: Now, creating: bool) -> [Vec<Row>; 2] {
        [false, true].map(|more| rows(&now, &Place { creating, more, ..Place::default() }))
    }

    #[test]
    fn the_pages_are_short_and_the_rest_is_under_more_options() {
        use Row::*;
        let off = Now::default();
        let [home, same] = both(off, false);
        assert_eq!((&home[..], home == same), (&[Name, Join, New][..], true));
        let [create, more] = both(off, true);
        assert_eq!(create, [Mode, Players, Shoot, HostCode, More]);
        assert_eq!(more, [&create[..], &[Share, Stars, Streets, World, HostDirect, OpenPort]].concat());
        let story = Now { chosen: crate::online::Mode::Story(2), ..off };
        assert!(!both(story, true)[0].contains(&Players), "a story has its number");
        assert_eq!(both(story, true)[1][4..], [Share, Stars, Streets, HostDirect, OpenPort], "and the host's weather");
        assert_eq!(both(Now { connecting: true, ..off }, true)[0], [Cancel]);
        // A session: what it shows and shares is folded away.
        let shown = [Untouched, Share, Names, Marks, Pin, Card, Messages];
        let [hosts, more] = both(host(), true);
        assert_eq!(hosts, [Invite, Say, Race, Shoot, Leave, More]);
        assert_eq!(more, [&hosts[..], &[Untouched, Share, Stars, Streets, World, Names, Marks, Pin, Card, Messages]].concat());
        let in_a_story = Now { mode: Some(crate::online::Mode::Story(2)), ..host() };
        assert!(!both(in_a_story, false)[1].contains(&World));
        let [guests, more] = both(guest(), false);
        assert_eq!(guests, [Invite, Say, Leave, More]);
        assert_eq!(more, [&guests[..], &shown].concat(), "a guest says there whether they are shot at");
        // A guest is told of a race and of the shooting while there is one, and decides neither.
        let told = both(Now { shooting: true, racing: true, ..guest() }, false);
        assert_eq!(told[0], [Invite, Say, RaceTold, ShootTold, Leave, More]);
        for now in [off, host(), guest(), Now { shooting: true, ..guest() }, with_two(host()), with_two(guest())] {
            for page in [both(now, false), both(now, true)] {
                assert!(page[0].iter().filter(|r| !matches!(r, Invite | Friends)).count() <= 5, "{page:?}");
            }
        }
    }

    /// Who has no F4 menu goes to a friend, calls them and answers them here; alone there is nobody to go to.
    #[test]
    fn a_friend_is_joined_and_answered_from_the_tab_without_the_f4_menu() {
        use Row::*;
        use super::super::look::act_on;
        use super::super::menu::{DOWN, LEFT, RIGHT};
        for now in [host(), guest()] {
            let one_more = both(with_two(now), false).map(|page| page.len());
            assert_eq!(one_more, both(now, false).map(|page| page.len() + 1), "one row for all who are there");
            assert!(!both(now, false)[1].contains(&Friends), "nobody is there");
        }
        // Opened with Enter or the arrow like the rest, and what is under it does something.
        let mut s = state();
        put(&mut s, with_two(host()), Friends);
        let short = shown_rows(&s).len();
        for (keys, rows) in [(CONFIRM, short + 3), (CONFIRM, short), (RIGHT, short + 3), (LEFT, short), (RIGHT, short + 3)] {
            act_on(&mut s, keys);
            assert_eq!((picked(&s), shown_rows(&s).len()), (Friends, rows));
        }
        assert_eq!(shown_rows(&s)[1..6], [Say, Friends, GoTo(0), GoTo(1), Bring]);
        assert!(!s.menu.look.online.more);
        act_on(&mut s, DOWN);
        assert_eq!(picked(&s), GoTo(0));
        assert!(label(&s, GoTo(0)).contains("Alex") && label(&s, GoTo(1)).contains("Sam"), "{}", label(&s, GoTo(1)));
        for row in [Accept, Refuse, GoTo(1), Bring] {
            assert!(!row.has_values() && control(&s, row) == Control::Button && !shown(&s, row).is_empty(), "{row:?}");
        }
        // What is held out is over the rest, in its own words; nobody asks about what lies there.
        let first = |held| both(Now { held: Some(held), ..guest() }, false)[0][..3].to_vec();
        assert_eq!(first(HeldAs::Gift), [Accept, Refuse, Invite]);
        assert_eq!(first(HeldAs::Call), [Accept, Refuse, Invite]);
        assert_eq!(first(HeldAs::Ground), [Accept, Invite, Say]);
        let mut said = [HeldAs::Gift, HeldAs::Call, HeldAs::Ground].map(|held| {
            put(&mut s, Now { held: Some(held), ..guest() }, Accept);
            assert!(label(&s, Accept).contains("Alex"));
            about(&s, Accept)
        });
        said.sort();
        assert!(said.windows(2).all(|two| two[0] != two[1]), "{said:?}");
        put(&mut s, with_two(host()), Say);
        // (No session of the engine's is on: what is asked is dropped there.)
        run(&mut s, GoTo(1));
        assert_eq!(s.menu.note, None);
        s.menu.look.online.pretended = None;
    }

    #[test]
    fn the_hosts_story_is_one_question_over_the_rest() {
        use Row::*;
        let asked = Now { offered: Some(2), story_open: true, ..guest() };
        let door = Now { mode: None, ..asked };
        assert_eq!(both(door, false)[0], [Story], "yes, or no and out");
        assert_eq!(both(Now { offered: None, ..door }, false)[0], [Leave], "not known yet");
        // In free roam already: the question comes over the rest, and goes with a no.
        assert_eq!(both(asked, false)[0], [Story, Invite, Say, Leave, More]);
        let no = Place { no_story: true, ..Place::default() };
        assert_eq!(rows(&asked, &no), [Invite, Say, Leave, More]);
        // Where no story can be played there is nothing to say yes to.
        assert!(!both(Now { story_open: false, ..asked }, false)[0].contains(&Story));
        let mut s = state();
        put(&mut s, Now { offered: Some(4), ..guest() }, Say);
        let (_, text, _) = heading(&s);
        assert_eq!(text, format("online.story.beside", &[&crate::online::Mode::Story(4).text()]));
    }

    fn state() -> State {
        super::super::cards::tests::state(None)
    }

    fn picked(s: &State) -> Row {
        shown_rows(s)[s.menu.look.row[s.menu.look.tab]]
    }

    /// The keys and a pad alike: into the page that creates a session, through its folded rows and
    /// back, the menu open all the while.
    #[test]
    fn enter_opens_a_page_or_the_folded_rows_and_back_goes_back() {
        use super::super::look::act_on;
        use super::super::menu::{DOWN, LEFT, RIGHT, UP};
        let mut s = state();
        put(&mut s, Now::default(), Row::New);
        act_on(&mut s, CONFIRM);
        assert_eq!((picked(&s), shown_rows(&s).len(), can_go_back(&s)), (Row::Mode, 5, true));
        // The same press twice in no time is not one on the new page.
        act_on(&mut s, CONFIRM);
        assert_eq!(s.menu.look.choosing, None);
        s.menu.look.online.since = None;
        act_on(&mut s, UP);
        assert_eq!(picked(&s), Row::More);
        for (keys, rows) in [(CONFIRM, 11), (CONFIRM, 5), (RIGHT, 11), (RIGHT, 11), (LEFT, 5), (CONFIRM, 11)] {
            act_on(&mut s, keys);
            assert_eq!((picked(&s), shown_rows(&s).len()), (Row::More, rows));
        }
        act_on(&mut s, DOWN);
        assert_eq!(picked(&s), Row::Share);
        act_on(&mut s, BACK);
        assert_eq!((picked(&s), shown_rows(&s).len(), can_go_back(&s)), (Row::New, 3, false));
        // Opened again, it is short again.
        s.menu.look.online.since = None;
        act_on(&mut s, CONFIRM);
        assert_eq!(shown_rows(&s).len(), 5);
    }

    /// The rows change under the cursor when a session begins, ends or asks: it stays on its row, and
    /// a press made on the rows before does nothing.
    #[test]
    fn the_cursor_keeps_its_row_and_a_press_meant_for_others_is_let_go() {
        use super::super::look::act_on;
        let mut s = state();
        put(&mut s, guest(), Row::Leave);
        let pretend = |s: &mut State, now| s.menu.look.online.pretended.as_mut().expect("pretended").now = now;
        let asked = Now { offered: Some(2), story_open: true, racing: true, ..guest() };
        pretend(&mut s, asked);
        act_on(&mut s, CONFIRM);
        assert_eq!((picked(&s), s.menu.note.clone()), (Row::Leave, None), "nobody left");
        assert!(just_turned(&s), "nor is a click where the question came one on it");
        // The session ends while its folded rows are open: the first page, and no press on it.
        put(&mut s, asked, Row::More);
        act_on(&mut s, CONFIRM);
        assert!(s.menu.look.online.more);
        pretend(&mut s, Now::default());
        act_on(&mut s, CONFIRM);
        assert_eq!((picked(&s), s.menu.look.online.more), (Row::Name, false));
        assert!(lock(&TYPING).as_ref().is_none_or(|typed| typed.row != Row::Name));
        // One that failed to begin gives its page back, on the row that asked for it.
        s.menu.look.online.creating = true;
        s.menu.look.online.from = Some(Row::HostCode);
        put(&mut s, Now { connecting: true, ..Now::default() }, Row::Cancel);
        pretend(&mut s, Now::default());
        assert!(follow(&mut s) && !follow(&mut s));
        assert_eq!(picked(&s), Row::HostCode);
    }

    /// Yes is lit first and taken with a second Enter; an arrow alone answers nothing, and neither
    /// does a press before the question could be read.
    #[test]
    fn the_hosts_question_is_answered_with_enter_only() {
        use super::super::look::act_on;
        use super::super::menu::{LEFT, RIGHT};
        let asked = Now { offered: Some(2), story_open: true, ..guest() };
        let mut s = state();
        put(&mut s, asked, Row::Story);
        act_on(&mut s, RIGHT);
        assert_eq!(s.menu.look.choosing, Some(1), "no is lit");
        act_on(&mut s, LEFT);
        assert_eq!(s.menu.look.choosing, Some(0));
        act_on(&mut s, BACK);
        assert_eq!((s.menu.look.choosing, picked(&s)), (None, Row::Story));
        act_on(&mut s, CONFIRM);
        assert_eq!(s.menu.look.choosing, Some(0), "yes is lit");
        // (No session is there to say yes in: said, so the yes went through.)
        act_on(&mut s, CONFIRM);
        assert_eq!(s.menu.note.as_deref(), Some(t("online.err.no_story")));
        s.menu.note = None;
        s.menu.look.online.since = Some(Instant::now());
        set_value(&mut s, Row::Story, 0);
        set_value(&mut s, Row::Story, 1);
        assert!(s.menu.note.is_none() && shown_rows(&s)[0] == Row::Story, "not read yet");
        // No, in free roam: the question goes and the session goes on.
        s.menu.look.online.since = None;
        set_value(&mut s, Row::Story, 1);
        assert_eq!((shown_rows(&s)[0], s.menu.note.clone()), (Row::Invite, None));
        // No, at the door: out.
        put(&mut s, Now { mode: None, ..asked }, Row::Story);
        set_value(&mut s, Row::Story, 1);
        assert_eq!(s.menu.note.as_deref(), Some(t("online.done.left")));
    }

    /// F puts back what is folded away too, and leaves the name and who is out of the shooting.
    #[test]
    fn a_reset_of_the_tab_takes_what_is_not_shown_with_it() {
        let all = parse(
            "name = Dave\nport = 9000\nupnp = 1\nplayers = 3\nshare = 0\nstars = 1\ntraffic = 0\nworld = 0\nnames = 0\nmessages = 0",
        );
        let back = all.back_to_default();
        assert_eq!((back.name.as_str(), back.port, back.players), ("Dave", 9000, PLAYERS_MOST));
        assert!(!back.open_port && back.share && back.screen == online_hud::Screen::default());
        assert!(!back.stars && back.streets && back.world);
        assert_eq!((Row::Untouched.default_on(), Row::Share.default_on()), (None, Some(true)));
        assert!(Row::Untouched.is_switch() && Row::Share.is_switch() && !Row::Story.is_switch());
    }

    #[test]
    fn the_modes_are_shown_and_each_can_be_chosen() {
        let mut s = state();
        let (names, at, default) = values(&s, Row::Mode);
        assert_eq!((names.len(), at, default), (3, 0, Some(0)));
        assert_eq!(names[0], t("online.mode.free"));
        let closed = !online::story_open();
        assert_eq!(dimmed(Row::Mode), [false, closed, closed]);
        if closed {
            assert_eq!(names[1], format("online.mode.story", &[&2]));
            set_value(&mut s, Row::Mode, 1);
            assert_eq!(lock(&CHOSEN).mode, Mode::Free);
            assert_eq!(s.menu.note.as_deref(), Some(t("online.mode.closed")));
        }
        let (names, _, default) = values(&s, Row::Players);
        assert_eq!((names.first().map(String::as_str), default), (Some("2"), Some(names.len() - 1)));
        assert_eq!(names.last().map(String::as_str), Some("8"));
    }

    /// The tab's texts are in every language, none is another's left as it was, and none names
    /// another project.
    #[test]
    fn the_tab_is_said_in_every_language() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        let read = |lang: &str| {
            let text = std::fs::read_to_string(folder.join(format!("{lang}.json"))).expect(lang);
            text.lines()
                .filter_map(|l| l.trim().trim_end_matches(',').split_once("\": \""))
                .map(|(k, v)| (k.trim_start_matches('"').to_owned(), v.trim_end_matches('"').to_owned()))
                .filter(|(k, _)| k.starts_with("online."))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let en = read("en");
        assert!(en.len() >= 90, "{}", en.len());
        // The modes stand side by side, so that all of them are seen: at the scale where the letters are rounded up
        // the most.
        let mut fonts = leonida_menu::style::Type::new(crate::settings::cards::font_source());
        let side_by_side = |fonts: &mut leonida_menu::style::Type, texts: &std::collections::BTreeMap<String, String>| {
            use leonida_menu::settings::{segmented_fits, size};
            let story = &texts["online.mode.story"];
            let names = [texts["online.mode.free"].clone(), story.replace("{0}", "2"), story.replace("{0}", "4")];
            names.iter().for_each(|name| fonts.want(name));
            let [atlas] = fonts.atlases([(leonida_menu::font::Face::Bold, size::CONTROL_PX.round() as u32)]);
            let widths = names.map(|name| atlas.measure(&name) as f32 + 2.0 * size::SEG_PAD);
            segmented_fits(&widths, size::SEG_GAP, size::SEG_MOST)
        };
        assert!(side_by_side(&mut fonts, &en));
        for lang in ["de", "es", "fr", "it", "pl", "pt-BR", "ru", "tr", "zh-CN", "zh-TW"] {
            let there = read(lang);
            assert!(side_by_side(&mut fonts, &there), "{lang}: the modes do not fit side by side");
            assert!(there.keys().eq(en.keys()), "{lang} has not the same texts");
            // To join a friend's session and to go to them in it are two things.
            assert_ne!(there["online.join.label"], there["online.friends.label"], "{lang}");
            for (key, said) in &there {
                assert_eq!(said.matches("{0}").count(), en[key].matches("{0}").count(), "{lang} {key}");
                assert!(!said.contains("Menyoo"), "{lang} {key}");
                if key.contains(".about") || key.ends_with(".text") {
                    assert_ne!(*said, en[key], "{lang} {key} is still English");
                }
            }
        }
    }

    /// Every row and word of the tab has its text.
    #[test]
    fn every_row_has_its_texts() {
        let has = |key: &str| {
            assert!(
                leonida_core::i18n::lookup(key).is_some(),
                "{key} has no text"
            )
        };
        let all = [
            Row::Name,
            Row::Join,
            Row::New,
            Row::Mode,
            Row::Players,
            Row::Shoot,
            Row::HostCode,
            Row::More,
            Row::HostDirect,
            Row::OpenPort,
            Row::Share,
            Row::Stars,
            Row::Streets,
            Row::World,
            Row::Accept,
            Row::Refuse,
            Row::Friends,
            Row::GoTo(1),
            Row::Bring,
            Row::Cancel,
            Row::Story,
            Row::Invite,
            Row::Say,
            Row::Race,
            Row::RaceTold,
            Row::ShootTold,
            Row::Leave,
            Row::Untouched,
            Row::Names,
            Row::Marks,
            Row::Pin,
            Row::Card,
            Row::Messages,
        ];
        for row in all {
            has(&format!("online.{}.about", key(row)));
            if matches!(row, Row::Stars | Row::Streets | Row::World) {
                has(&format!("online.active.{}", key(row)));
            } else if !matches!(row, Row::RaceTold | Row::ShootTold | Row::Accept) {
                has(&format!("online.{}.label", key(row)));
            }
        }
        let words = "tab back home.title home.text create.text connecting.text cancel.text alone.text with mode.free mode.story \
            mode.about_story mode.closed story.about_beside story.asked story.until story.beside \
            shoot_told.out race.on do.join do.create do.host do.cancel do.invite do.write do.start do.stop do.leave \
            do.take do.refuse do.go do.bring ground.label ground.about \
            hud.race hud.race.go hud.race.finish hud.race.won hud.shoot.on hud.shoot.off \
            err.no_point err.no_race err.no_story hud.joined hud.left hud.you hud.more hud.key hud.write \
            warning partly typing done.copied done.left done.ended status.off status.connecting status.alone \
            status.waiting status.players status.code status.code_dead status.offered relay.gone relay.back err.busy \
            err.sent_away hud.not_given hud.not_got err.off err.already err.broken err.no_game err.build \
            err.hook err.saves no_saves err.no_room err.full err.password err.no_answer err.other err.copy err.join_text \
            err.not_said err.invite_short err.invite_wrong invite_old pin.never pin.far pin.always";
        words
            .split_whitespace()
            .for_each(|word| has(&format!("online.{word}")));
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
        // AltGr+V types what the layout has there, and pastes nothing.
        typed.text.clear();
        let alt_gr = [0x11, 0xA2, RIGHT_ALT, VK_V];
        let pasted = || Some("secret".into());
        assert_eq!(
            typed.step(0, &alt_gr, |k| (k == VK_V).then_some('@'), pasted),
            Typed::Changed
        );
        assert_eq!(typed.text, "@");
        assert_eq!(typed.step(0, &[], char_of, none), Typed::Same);
        assert_eq!(typed.step(0, &alt_gr, |_| None, pasted), Typed::Same);
        assert_eq!(typed.text, "@");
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
