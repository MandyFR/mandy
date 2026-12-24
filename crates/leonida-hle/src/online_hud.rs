//! What an online session shows over the game, F1 closed: the name over each other player with a
//! thin bar of health, a mark at the picture's edge for one out of view, a card that lists the
//! players when one comes or goes, and short messages (who came and went, the chat, and the chat
//! line being typed: `settings::online::over_game`). In a race: the 3-2-1, who is where, and a mark
//! on the finish.
//!
//! **Alone there is none of it.** [`begin`] is called once a session is on; it starts one thread
//! and gives the renderer something to ask at each present (`leonida_gpu::overlay::sprites`). Both
//! end with the session.
//!
//! The thread looks at the session ten times a second ([`Story`]) and paints what changed
//! ([`Brush`]); a present only places the pictures ([`place`]) by the camera and the players of the
//! title's last update (`leonida_coop::coop::hud_view`).
//!
//! Names and chat are other players' words: cut to a width and drawn letter by letter, never read
//! for anything else.

mod brush;

use std::collections::VecDeque;
use std::panic::catch_unwind;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use leonida_coop::coop::{self, HudCamera, HudPlayer, HudRace, HudRacePhase, HudView};
use leonida_core::i18n::{format, text as t};
use leonida_gpu::overlay::sprites::{self, Picture, Placed};
use leonida_mp::{CameraBasis, OffscreenCompassProjector};

use crate::{online, settings};
use brush::{Brush, Paint, Racer};

/// What the player wants shown (F1 > Online, `online.ini`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Screen {
    pub(crate) names: bool,
    pub(crate) card: bool,
    pub(crate) messages: bool,
}

impl Default for Screen {
    fn default() -> Screen {
        Screen {
            names: true,
            card: true,
            messages: true,
        }
    }
}

static NAMES: AtomicBool = AtomicBool::new(true);
static CARD: AtomicBool = AtomicBool::new(true);
static MESSAGES: AtomicBool = AtomicBool::new(true);

pub(crate) fn set_screen(s: Screen) {
    NAMES.store(s.names, Ordering::Relaxed);
    CARD.store(s.card, Ordering::Relaxed);
    MESSAGES.store(s.messages, Ordering::Relaxed);
}

fn screen() -> Screen {
    Screen {
        names: NAMES.load(Ordering::Relaxed),
        card: CARD.load(Ordering::Relaxed),
        messages: MESSAGES.load(Ordering::Relaxed),
    }
}

/// How long the card stays once somebody came or went, and a message once it came.
const CARD_FOR: Duration = Duration::from_secs(8);
const MESSAGE_FOR: Duration = Duration::from_secs(6);
/// The end of either, over which it fades.
const FADE: Duration = Duration::from_millis(450);
/// Messages shown at once.
const MOST_MESSAGES: usize = 5;
/// Names on the card; the others are counted.
const MOST_NAMES: usize = 8;
/// A guest finds players there already: those seen this soon did not just come.
const SETTLING: Duration = Duration::from_secs(3);
/// A session's picture of the world older than this is not the one on the screen (it loads).
const FRESH: Duration = Duration::from_millis(300);
/// The most letters of a name and of a message that are looked at (they are cut to a width then).
const NAME_LETTERS: usize = 24;
const TEXT_LETTERS: usize = 160;

/// What a message says.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Said {
    Came(String),
    Went(String),
    Chat {
        from: String,
        text: String,
    },
    /// Something of Mandy's own.
    Note(String),
}

/// What happened in the session, as far as it is still shown.
struct Story {
    /// The players at the last look; none before the first.
    known: Option<Vec<(u32, String)>>,
    /// Until when the players a guest sees were there before (from the first one seen).
    settled: Option<Instant>,
    /// The number of the last chat line seen.
    chat: u64,
    messages: VecDeque<(Said, Instant)>,
    card_until: Option<Instant>,
    /// Whether the players could shoot each other at the last look.
    shoot: bool,
}

impl Story {
    /// A session's beginning, the chat lines up to the number `chat` being another's.
    fn new(chat: u64) -> Story {
        Story {
            known: None,
            settled: None,
            chat,
            messages: VecDeque::new(),
            card_until: None,
            shoot: false,
        }
    }

    /// A look at the session at `now`.
    fn look(&mut self, view: &HudView, now: Instant) {
        let is: Vec<(u32, String)> = view
            .players
            .iter()
            .map(|p| (p.id, online::printable(&p.name, NAME_LETTERS)))
            .collect();
        if self.settled.is_none() && !is.is_empty() {
            self.settled = Some(now + SETTLING);
        }
        let there_before = !view.host && self.settled.is_none_or(|until| now < until);
        let was = self.known.replace(is.clone());
        if was.as_ref().is_none_or(|was| {
            was.len() != is.len() || was.iter().zip(&is).any(|(a, b)| a.0 != b.0)
        }) {
            self.card_until = Some(now + CARD_FOR);
        }
        // (At the first look a host's first guest may be there already: they just came.)
        let was = was.unwrap_or_default();
        let missing = |all: &[(u32, String)], id: u32| all.iter().all(|p| p.0 != id);
        for (_, name) in is.iter().filter(|p| missing(&was, p.0) && !there_before) {
            self.say(Said::Came(name.clone()), now);
        }
        for (_, name) in was.iter().filter(|p| missing(&is, p.0)) {
            self.say(Said::Went(name.clone()), now);
        }
        if std::mem::replace(&mut self.shoot, view.shoot) != view.shoot {
            let said = if view.shoot { "online.hud.shoot.on" } else { "online.hud.shoot.off" };
            self.say(Said::Note(t(said).to_owned()), now);
        }
        for line in view.chat.iter().filter(|c| c.number > self.chat) {
            let from = online::printable(sender(&line.sender), NAME_LETTERS);
            let text = online::printable(&line.text, TEXT_LETTERS);
            self.messages.push_back((Said::Chat { from, text }, now));
        }
        self.chat = view
            .chat
            .last()
            .map_or(self.chat, |c| c.number.max(self.chat));
        self.forget(now);
    }

    fn say(&mut self, what: Said, now: Instant) {
        self.messages.push_back((what, now));
        self.forget(now);
    }

    fn forget(&mut self, now: Instant) {
        self.messages
            .retain(|(_, at)| now.saturating_duration_since(*at) < MESSAGE_FOR);
        while self.messages.len() > MOST_MESSAGES {
            self.messages.pop_front();
        }
    }
}

/// Who said a chat line, without the console the engine puts before some names (`[PC] Tweek`).
fn sender(from: &str) -> &str {
    ["[PC] ", "[PS5] ", "[LNX] ", "[?] "]
        .iter()
        .find_map(|tag| from.strip_prefix(tag))
        .unwrap_or(from)
}

/// How solid what goes at `until` is at `now`.
fn fading(until: Instant, now: Instant) -> f32 {
    (until.saturating_duration_since(now).as_secs_f32() / FADE.as_secs_f32()).min(1.0)
}

/// The sizes at a 1080-line picture, in pixels.
mod size {
    /// A name's letters by distance: the largest up to the first of [`FAR`].
    pub const NAME: [f32; 4] = [17.0, 15.0, 13.5, 12.0];
    /// Where the next size of the name begins, in metres.
    pub const FAR: [f32; 3] = [12.0, 35.0, 80.0];
    /// The widest a name gets, in letters' heights.
    pub const NAME_W: f32 = 12.0;
    /// The name begins to fade here, and is replaced by the mark with the distance there.
    pub const FADES_FROM: f32 = 40.0;
    pub const MARK_FROM: f32 = 250.0;
    pub const MARK: f32 = 13.5;
    pub const ARROW: f32 = 18.0;
    /// Between the picture's edge and the point of an arrow at it.
    pub const EDGE: f32 = 30.0;
    pub const MARGIN: f32 = 28.0;
    pub const CARD_W: f32 = 214.0;
    pub const MESSAGE: f32 = 15.0;
    pub const MESSAGE_W: f32 = 430.0;
    pub const GAP: f32 = 5.0;
    /// The 3-2-1 of a race, and where it stands: a share of the picture's height.
    pub const BIG: f32 = 72.0;
    pub const BIG_AT: f32 = 0.20;
    /// Where the messages end, over the title's minimap: a share of the picture's height.
    pub const MESSAGES_AT: f32 = 0.70;
}

/// An output `height` lines high against the 1080 of [`size`]; no smaller than can be read.
fn scale(height: u32) -> f32 {
    (height.max(1) as f32 / 1080.0).clamp(0.8, 3.0)
}

/// Which of [`size::NAME`] a player `metres` away has.
fn level(metres: f32) -> usize {
    size::FAR.iter().filter(|from| metres >= **from).count()
}

/// A distance in words: to the metre near, to ten farther, in kilometres past one.
fn distance(metres: f32) -> String {
    let m = if metres.is_finite() {
        metres.max(0.0)
    } else {
        0.0
    };
    if m < 99.5 {
        format!("{} m", m.round() as u32)
    } else if m < 995.0 {
        format!("{} m", (m / 10.0).round() as u32 * 10)
    } else {
        leonida_core::i18n::decimal(&format!("{:.1} km", m / 1000.0))
    }
}

/// How many ways an arrow points.
const WAYS: usize = 48;

/// Which of the arrows points along `angle` (radians, clockwise from the right, as the picture's
/// rows go down).
fn way(angle: f32) -> usize {
    let turn = if angle.is_finite() {
        angle / std::f32::consts::TAU
    } else {
        0.0
    };
    (turn.rem_euclid(1.0) * WAYS as f32).round() as usize % WAYS
}

/// A player's two pictures: the name over them, and the mark when they are out of view or far.
struct Tag {
    id: u32,
    name: Arc<Picture>,
    mark: Arc<Picture>,
}

/// What the thread painted last, for the presents to place.
struct Scene {
    /// The output's height it is painted for.
    height: u32,
    tags: Vec<Tag>,
    /// By [`way`].
    arrows: Vec<Arc<Picture>>,
    card: Option<(Arc<Picture>, Option<Instant>)>,
    /// Who is where in the race, and the 3-2-1.
    board: Option<Arc<Picture>>,
    big: Option<Arc<Picture>>,
    /// The oldest first, and when each goes.
    messages: Vec<(Arc<Picture>, Instant)>,
    draft: Option<Arc<Picture>>,
    /// The title shows its own menu or map: no names over that.
    covered: bool,
}

/// What the scene is made of beside the session.
struct Around {
    screen: Screen,
    height: u32,
    /// The chat line being typed.
    draft: Option<String>,
    /// The chat's key, as shown.
    key: Option<String>,
    covered: bool,
}

fn scene(
    brush: &mut Brush,
    story: &Story,
    view: Option<&HudView>,
    around: &Around,
    now: Instant,
) -> Scene {
    let mut tags = Vec::new();
    let mut card = None;
    if let Some(view) = view {
        if around.screen.names
            && let Some(camera) = &view.camera
        {
            tags = view
                .players
                .iter()
                .filter_map(|p| tag(brush, p, camera, now))
                .collect();
        }
        if around.screen.card {
            card = brush
                .paint(card_of(view, around.key.as_deref()), now)
                .map(|p| (p, story.card_until));
        }
    }
    // A race is shown whatever is turned off: who is in it has to see its start and its finish.
    let race = view.and_then(|v| Some((v, v.race.as_ref()?)));
    if let Some((view, race)) = race {
        tags.extend(view.camera.as_ref().and_then(|c| finish_tag(brush, race, c, now)));
    }
    let board = race.and_then(|(_, race)| brush.paint(board_of(race)?, now));
    let big = race.and_then(|(_, race)| brush.paint(Paint::Big(big_of(race)?), now));
    let arrows = if tags.is_empty() {
        Vec::new()
    } else {
        (0..WAYS)
            .filter_map(|way| brush.paint(Paint::Arrow(way), now))
            .collect()
    };
    // What Mandy itself has to say (the session ended, a line not sent) is not turned off with
    // the others.
    let messages = story
        .messages
        .iter()
        .filter(|(said, _)| around.screen.messages || matches!(said, Said::Note(_)))
        .filter_map(|(said, at)| {
            Some((
                brush.paint(Paint::Message(said.clone()), now)?,
                *at + MESSAGE_FOR,
            ))
        })
        .collect();
    let draft = around
        .draft
        .as_ref()
        .and_then(|text| brush.paint(Paint::Draft(text.clone()), now));
    Scene {
        height: around.height,
        tags,
        arrows,
        card,
        board,
        big,
        messages,
        draft,
        covered: around.covered,
    }
}

fn tag(brush: &mut Brush, p: &HudPlayer, camera: &HudCamera, now: Instant) -> Option<Tag> {
    let head = p.head?;
    let metres = apart(head, camera.pos);
    let name = online::printable(&p.name, NAME_LETTERS);
    let health = if p.dead {
        0
    } else {
        p.health_pct.clamp(1, 100)
    };
    let over = Paint::Name {
        name: name.clone(),
        level: level(metres),
        health,
    };
    let mark = Paint::Mark {
        name,
        distance: distance(metres),
    };
    Some(Tag {
        id: p.id,
        name: brush.paint(over, now)?,
        mark: brush.paint(mark, now)?,
    })
}

/// The finish among the [`Tag`]s: a number no player has.
const FINISH: u32 = 0;

/// The mark on the finish of a race, near or far; none once it is over.
fn finish_tag(brush: &mut Brush, race: &HudRace, camera: &HudCamera, now: Instant) -> Option<Tag> {
    if race.phase == HudRacePhase::Over || race.rows.iter().any(|r| r.own && r.done_ms.is_some()) {
        return None;
    }
    let mark = brush.paint(
        Paint::Mark {
            name: t("online.hud.race.finish").to_owned(),
            distance: distance(apart(race.finish, camera.pos)),
        },
        now,
    )?;
    Some(Tag {
        id: FINISH,
        name: mark.clone(),
        mark,
    })
}

/// How long the start is said once it is there.
const GO_FOR_MS: u32 = 1_200;

/// What stands large in the middle: 3, 2, 1, go.
fn big_of(race: &HudRace) -> Option<String> {
    match race.phase {
        HudRacePhase::Countdown { left_ms } => Some(left_ms.div_ceil(1_000).clamp(1, 9).to_string()),
        HudRacePhase::Live { ms } if ms < GO_FOR_MS => Some(t("online.hud.race.go").to_owned()),
        _ => None,
    }
}

/// Rows of the board of a race; past them the others are counted.
const MOST_RACERS: usize = 8;

/// Who is where: the time of those who arrived, the way left of the others.
fn board_of(race: &HudRace) -> Option<Paint> {
    if race.rows.is_empty() {
        return None;
    }
    let over = race.phase == HudRacePhase::Over;
    let title = match race.rows.first() {
        Some(first) if over && first.done_ms.is_some() => {
            format("online.hud.race.won", &[&online::printable(&first.name, NAME_LETTERS)])
        }
        _ => t("online.hud.race").to_owned(),
    };
    let clock = match race.phase {
        HudRacePhase::Live { ms } => format!("{}:{:02}", ms / 60_000, ms / 1_000 % 60),
        _ => String::new(),
    };
    let row = |(i, r): (usize, &coop::HudRacer)| Racer {
        place: format!("{}", i + 1),
        name: online::printable(&r.name, NAME_LETTERS),
        right: match r.done_ms {
            Some(ms) => {
                format!("{}:{:02}.{}", ms / 60_000, ms / 1_000 % 60, ms / 100 % 10)
            }
            None => distance(r.metres),
        },
        own: r.own,
    };
    Some(Paint::Board {
        title,
        clock,
        rows: race.rows.iter().enumerate().take(MOST_RACERS).map(row).collect(),
    })
}

/// The card: how many players and the time a packet takes, then their names.
fn card_of(view: &HudView, key: Option<&str>) -> Paint {
    let title = match view.players.len() {
        0 if view.host => t("online.status.alone").to_owned(),
        0 => t("online.status.waiting").to_owned(),
        n => format("online.status.players", &[&(n + 1)]),
    };
    let ms = |ms: Option<u32>| ms.map_or("?".to_owned(), |ms| format!("{ms} ms"));
    // A host with some friends: each of them is as far as they are, and says it on their own line.
    let each = view.host && view.players.len() > 1;
    let own = online::printable(&view.own_name, NAME_LETTERS);
    let mut names = vec![(format("online.hud.you", &[&own]), String::new())];
    let ping_of = |p: &HudPlayer| if each { ms(p.rtt_ms) } else { String::new() };
    names.extend(view.players.iter().map(|p| (online::printable(&p.name, NAME_LETTERS), ping_of(p))));
    let all_there = names.len() <= MOST_NAMES;
    if !all_there {
        let left = names.len() - (MOST_NAMES - 1);
        names.truncate(MOST_NAMES - 1);
        names.push((format("online.hud.more", &[&left]), String::new()));
    }
    let ping = match view.rtt_ms.filter(|_| !view.players.is_empty()) {
        Some(_) if each && all_there => String::new(),
        // (There is no line for some of them: the farthest, by name.)
        Some(_) if each => online::farthest(view.players.iter().map(|p| (p.name.as_str(), p.rtt_ms))).unwrap_or_default(),
        is => is.map_or(String::new(), |is| ms(Some(is))),
    };
    let foot = key.map_or(String::new(), |key| format("online.hud.key", &[&key]));
    Paint::Card {
        title,
        ping,
        names,
        foot,
    }
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Where a player's head falls on an output, some pixels in from its sides.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    at: (f32, f32),
    metres: f32,
    in_view: bool,
    /// Which way they are from the middle of the picture ([`way`]).
    angle: f32,
}

/// `head` seen by `camera` on an output of `w` by `h`; out of view, at the edge `edge` in from
/// its sides.
fn seen(camera: &HudCamera, head: [f32; 3], (w, h): (u32, u32), edge: f32) -> Seen {
    let basis = CameraBasis {
        pos: camera.pos,
        right: camera.right,
        fwd: camera.fwd,
        up: camera.up,
        vfov_deg: camera.vfov_deg,
    };
    let p = OffscreenCompassProjector::new(w as f32, h as f32, edge).project(&basis, head);
    Seen {
        at: (p.screen_x, p.screen_y),
        metres: p.distance_m,
        in_view: p.on_screen,
        angle: p.arrow_angle_rad,
    }
}

/// A name fades from when its player has said nothing for so long, and is gone after so long, in ms: they go from the
/// session much later. Who loads still says that they stand.
const SILENT_MS: (f32, f32) = (2_000.0, 3_500.0);

/// How much is left of the name of a player who has said nothing for `silent_ms`.
fn heard(silent_ms: u32) -> f32 {
    let (from, to) = SILENT_MS;
    1.0 - ((silent_ms as f32 - from) / (to - from)).clamp(0.0, 1.0)
}

/// How solid a name `metres` away is.
fn solid(metres: f32) -> f32 {
    let far =
        ((metres - size::FADES_FROM) / (size::MARK_FROM - size::FADES_FROM)).clamp(0.0, 1.0);
    1.0 - 0.6 * far
}

/// A box on the output: left, top, width, height.
type Area = (i32, i32, i32, i32);

/// `b` moved up (or down) until it covers none of `taken`: two players side by side, or in one car.
fn clear_of(taken: &[Area], mut b: Area, up: bool) -> Area {
    for _ in 0..=taken.len() {
        let hit = taken.iter().find(|t| {
            b.0 < t.0 + t.2 && t.0 < b.0 + b.2 && b.1 < t.1 + t.3 && t.1 < b.1 + b.3
        });
        match hit {
            Some(t) if up => b.1 = t.1 - b.3 - 2,
            Some(t) => b.1 = t.1 + t.3 + 2,
            None => break,
        }
    }
    b
}

/// What else is on the screen at a present.
#[derive(Clone, Copy, Default)]
struct Over {
    /// F1 is open, this wide.
    menu: Option<f32>,
    /// The trainer menu (F4) is, where the card stands.
    trainer: bool,
}

/// The scene's pictures at their places on an output of `size`.
fn place(
    scene: &Scene,
    view: Option<&HudView>,
    over: Over,
    size: (u32, u32),
    now: Instant,
) -> Vec<Placed> {
    let mut out = Vec::new();
    if scene.height != size.1 {
        return out;
    }
    let s = scale(size.1);
    let margin = (size::MARGIN * s).round() as i32;
    // Top right: the race, then the card; beside the menu while it is open, if there is room, and
    // not under the trainer's.
    let mut corner: Vec<Placed> = Vec::new();
    // What they cover: names go under it.
    let mut kept: Option<Area> = None;
    let mut top = margin;
    let mut show = |picture: &Arc<Picture>, otherwise: f32| {
        let wide = picture.width as i32;
        let opacity = match over.menu {
            Some(menu) if (size.0 as f32 - menu) / 2.0 >= (wide + 2 * margin) as f32 => 1.0,
            Some(_) => 0.0,
            None if over.trainer => 0.0,
            None => otherwise,
        };
        if opacity > 0.0 {
            let at = (size.0 as i32 - wide - margin, top);
            corner.push(Placed { picture: picture.clone(), at, opacity });
            top += picture.height as i32;
            let widest = kept.map_or(wide, |k| k.2.max(wide));
            kept = Some((size.0 as i32 - widest - margin, margin, widest, top - margin));
            top += (2.0 * size::GAP * s).round() as i32;
        }
    };
    if let Some(board) = &scene.board {
        show(board, 1.0);
    }
    if let Some((picture, until)) = &scene.card {
        show(picture, until.map_or(0.0, |until| fading(until, now)));
    }
    if over.menu.is_none() {
        let fresh = |v: &&HudView| now.saturating_duration_since(v.at) < FRESH;
        if let Some(view) = view.filter(fresh)
            && !scene.covered
            && let Some(camera) = &view.camera
        {
            place_tags(scene, view, camera, size, kept, now.saturating_duration_since(view.at), &mut out);
        }
        if let Some(big) = &scene.big {
            let x = (size.0 as i32 - big.width as i32) / 2;
            out.push(Placed {
                picture: big.clone(),
                at: (x, (size.1 as f32 * size::BIG_AT) as i32),
                opacity: 1.0,
            });
        }
        // From the line being typed up to the oldest message.
        let mut bottom = (size.1 as f32 * size::MESSAGES_AT) as i32;
        let lines = scene.draft.iter().map(|p| (p, 1.0));
        let messages = scene.messages.iter().rev();
        for (picture, opacity) in
            lines.chain(messages.map(|(p, until)| (p, fading(*until, now))))
        {
            let top = bottom - picture.height as i32;
            out.push(Placed {
                picture: picture.clone(),
                at: (margin, top),
                opacity,
            });
            bottom = top - (size::GAP * s).round() as i32;
        }
    }
    out.extend(corner);
    out
}

fn place_tags(
    scene: &Scene,
    view: &HudView,
    camera: &HudCamera,
    size: (u32, u32),
    // The place of the race and the player card: names go under it.
    kept: Option<Area>,
    // How long ago the view was taken.
    since: Duration,
    out: &mut Vec<Placed>,
) {
    let s = scale(size.1);
    let mut there: Vec<(&Tag, Seen, f32)> = scene
        .tags
        .iter()
        .filter_map(|tag| {
            let (head, left) = if tag.id == FINISH {
                (view.race.as_ref()?.finish, 1.0)
            } else {
                let player = view.players.iter().find(|p| p.id == tag.id)?;
                let silent = since.as_millis().min(60_000) as u32 + player.silent_ms;
                (player.head?, heard(silent))
            };
            (left > 0.0).then(|| (tag, seen(camera, head, size, size::EDGE * s), left))
        })
        .filter(|(_, seen, _)| seen.at.0.is_finite() && seen.at.1.is_finite())
        .collect();
    // The nearest keeps its place, the others make way.
    there.sort_by(|a, b| a.1.metres.total_cmp(&b.1.metres));
    let mut taken: Vec<Area> = Vec::with_capacity(there.len());
    for (tag, seen, left) in &there {
        let near = seen.in_view && seen.metres < size::MARK_FROM;
        let picture = if near { &tag.name } else { &tag.mark };
        let (w, h) = (picture.width as f32, picture.height as f32);
        let (x, y) = if seen.in_view {
            (seen.at.0 - w / 2.0, seen.at.1 - h - 6.0 * s)
        } else {
            // Inward of the arrow.
            let (sin, cos) = seen.angle.sin_cos();
            let away = size::ARROW * s * 0.8;
            (
                seen.at.0 - cos * (w / 2.0 + away) - w / 2.0,
                seen.at.1 - sin * (h / 2.0 + away) - h / 2.0,
            )
        };
        // Whole on the picture, so that two against an edge are kept apart as they are shown.
        let inside = |at: f32, long: f32, room: u32| {
            at.clamp(0.0, (room as f32 - long).max(0.0)).round() as i32
        };
        let area = (
            inside(x, w, size.0),
            inside(y, h, size.1),
            w as i32,
            h as i32,
        );
        let up = seen.in_view || seen.at.1 > size.1 as f32 / 2.0;
        let area = clear_of(kept.as_slice(), area, false);
        let area = clear_of(&taken, area, up);
        taken.push(area);
        out.push(Placed {
            picture: picture.clone(),
            at: (area.0, area.1),
            opacity: left * match (near, seen.in_view) {
                // Where everybody is going: plain to see from afar.
                _ if tag.id == FINISH => 1.0,
                (true, _) => solid(seen.metres),
                (false, true) => 0.7,
                (false, false) => 0.9,
            },
        });
        if !seen.in_view
            && let Some(arrow) = scene.arrows.get(way(seen.angle))
        {
            let half = arrow.width as f32 / 2.0;
            let at = (
                (seen.at.0 - half).round() as i32,
                (seen.at.1 - half).round() as i32,
            );
            out.push(Placed {
                picture: arrow.clone(),
                at,
                opacity: *left,
            });
        }
    }
}

static SCENE: Mutex<Option<Arc<Scene>>> = Mutex::new(None);
/// The output's height at the last present.
static HEIGHT: AtomicU32 = AtomicU32::new(1080);
/// Whether the thread runs; it ends under this lock.
static RUNS: Mutex<bool> = Mutex::new(false);
/// Notes to show ([`tell`]).
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Shows `text` among the messages of the session on.
pub(crate) fn tell(text: String) {
    if *lock(&RUNS) {
        lock(&NOTES).push(text);
    }
}

/// The messages `f` shows, as if a session were on.
#[cfg(test)]
pub(crate) fn said_by(f: impl FnOnce()) -> Vec<String> {
    *lock(&RUNS) = true;
    f();
    *lock(&RUNS) = false;
    std::mem::take(&mut *lock(&NOTES))
}

/// A session is on: shows what this module shows until it ends.
pub(crate) fn begin() {
    let mut runs = lock(&RUNS);
    if *runs {
        // Still showing the end of the session before; it goes on with this one.
        return;
    }
    // The engine reads the title's camera only while it has names to draw.
    coop::set_show_nametags(true);
    let started = std::thread::Builder::new()
        .name("leonida-online-hud".into())
        .spawn(|| {
            if catch_unwind(run).is_err() {
                tracing::error!("online: what is shown over the game failed; it is taken away");
                end(&mut lock(&RUNS));
            }
        });
    match started {
        Ok(_) => {
            *runs = true;
            sprites::show(Arc::new(present));
        }
        Err(e) => tracing::warn!("online: nothing is shown over the game: {e}"),
    }
}

fn end(runs: &mut bool) {
    sprites::hide();
    *lock(&SCENE) = None;
    lock(&NOTES).clear();
    *runs = false;
}

/// What a present of an output `width` by `height` shows.
fn present(width: u32, height: u32) -> Vec<Placed> {
    HEIGHT.store(height, Ordering::Relaxed);
    let Some(scene) = lock(&SCENE).clone() else {
        return Vec::new();
    };
    let over = Over {
        menu: settings::menu_open().then(|| settings::menu_width(width, height)),
        trainer: leonida_menu::is_open(),
    };
    let view = coop::hud_view();
    place(
        &scene,
        view.as_deref(),
        over,
        (width, height),
        Instant::now(),
    )
}

/// How often the thread looks; more often while a line is typed.
const EVERY: Duration = Duration::from_millis(100);
const EVERY_TYPING: Duration = Duration::from_millis(33);

fn run() {
    let mut story = Story::new(coop::hud_last_chat());
    let mut brush: Option<(u32, Brush)> = None;
    let mut was_on = true;
    loop {
        let now = Instant::now();
        let on = online::active();
        if on && !was_on {
            story = Story::new(coop::hud_last_chat());
        }
        let view = coop::hud_view();
        if let Some(view) = view.as_deref() {
            story.look(view, now);
        }
        let by_itself = !on && online::ended_by_itself();
        if was_on && by_itself {
            story.say(Said::Note(online::ended()), now);
        }
        was_on = on;
        for note in lock(&NOTES).drain(..) {
            story.say(Said::Note(note), now);
        }
        story.forget(now);
        // Without a session: until what it still had to say was read.
        if !on && (!by_itself || story.messages.is_empty()) {
            let mut runs = lock(&RUNS);
            // (One begun meanwhile goes on with this thread.)
            if !online::active() {
                end(&mut runs);
                return;
            }
        }
        let height = HEIGHT.load(Ordering::Relaxed);
        if brush.as_ref().is_none_or(|(at, _)| *at != height) {
            brush = Some((height, Brush::new(settings::font_source, scale(height))));
        }
        let around = Around {
            screen: screen(),
            height,
            draft: settings::draft(),
            key: settings::chat_key(),
            covered: crate::mousehook::is_world_covered(),
        };
        if let Some((_, brush)) = &mut brush {
            let scene = scene(brush, &story, view.as_deref(), &around, now);
            *lock(&SCENE) = Some(Arc::new(scene));
            brush.tidy(now);
        }
        std::thread::sleep(if around.draft.is_some() {
            EVERY_TYPING
        } else {
            EVERY
        });
    }
}

#[cfg(test)]
mod tests;
