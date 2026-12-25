//! Leonida's limits on a session. Written for Leonida. The engine lets a host, or a packet that
//! says it comes from a server, set a player's money, spawn vehicles, run random effects and pull
//! players about, and its story mode ends the guests' own missions. In Leonida no player can do
//! any of that to another's game, so that a session leaves the player's money and missions, and
//! so the save, alone. On from [`crate::hook::leonida_attach`]; the engine's own tests run
//! without it.
//!
//! What passes depends on what the session is **for this player** ([`Mode`]): the host's word
//! alone opens nothing. A guest of a story session gets the host's missions only once this
//! player said yes to them (`coop::leonida_story_yes`), from the host only and within [`Bounds`].

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use crate::coop::{
    CoopEventKind, CoopTickActions, MissionLifecycleCmd, RemotePeerRenderState, ScreenFadeCmd,
    WS_PED_FLAG_DEAD, WorldEnvSyncCmd, WorldNpcCombatStateCmd,
};
use crate::hook::MainThreadCmd;
use crate::share::SharedCmd;
use menyoo_mp_proto::{Offer, OfferKind, ShareMsg, Thing, ThingKind};

mod open;
pub use open::EFFECTS;
use open::Open;

static ON: AtomicBool = AtomicBool::new(false);

/// « Share everything » ([`open`]): what friends may do to this game.
static EVERYTHING: AtomicBool = AtomicBool::new(true);

pub fn everything() -> bool {
    EVERYTHING.load(Ordering::Acquire)
}

/// On, all the engine can share passes, within its limits; off, only what [`allowed`] names. At
/// once, in a session too: what was changed is given back at the title's next update.
pub fn set_everything(on: bool) {
    EVERYTHING.store(on, Ordering::Release);
}

pub(crate) fn set(on: bool) {
    ON.store(on, Ordering::Release);
}

#[inline]
pub(crate) fn on() -> bool {
    ON.load(Ordering::Acquire)
}

/// What the session on is for this player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    /// The world is shared, missions are each player's own.
    Free = 0,
    /// A guest who just came: the host's mode is not known yet, or it is the story and this
    /// player has not said yes. Nothing of the host's reaches the game meanwhile.
    Door = 1,
    /// This player hosts the story: the missions are this game's own.
    StoryHost = 2,
    /// A guest who said yes to the host's story.
    StoryGuest = 3,
}

static MODE: AtomicU8 = AtomicU8::new(Mode::Free as u8);

pub fn mode() -> Mode {
    match MODE.load(Ordering::Acquire) {
        1 => Mode::Door,
        2 => Mode::StoryHost,
        3 => Mode::StoryGuest,
        _ => Mode::Free,
    }
}

pub(crate) fn enter(mode: Mode) {
    MODE.store(mode as u8, Ordering::Release);
}

/// Whether missions are played together, as far as this player is concerned.
#[inline]
pub(crate) fn story() -> bool {
    matches!(mode(), Mode::StoryHost | Mode::StoryGuest)
}

/// Whether a queued command is one the engine may not run. Only packets queue commands here
/// (Leonida's tab never does), money, vehicles and teleports among them.
pub(crate) fn refuses(cmd: &MainThreadCmd) -> bool {
    on() && !runs(cmd)
}

/// The commands that run: leaving, and a server's time and weather.
fn runs(cmd: &MainThreadCmd) -> bool {
    matches!(
        cmd,
        MainThreadCmd::CoopLeaveLobby | MainThreadCmd::ServerSyncWorld { .. }
    )
}

/// Leaves of a step's actions what the session is made of for this player.
pub(crate) fn keep(actions: &mut CoopTickActions) {
    if !on() {
        return;
    }
    let (mode, all, now) = (mode(), everything(), Instant::now());
    if !all && actions.summon_pos.take().is_some() {
        // « Everybody here » of a host this player does not let pull them about: they are asked.
        let host = actions.peers.iter().find(|p| p.is_host).map(|p| p.peer_id);
        let ask = |id| crate::coop::leonida_invitation(id, crate::coop::local_peer_id());
        actions.shared.extend(host.map(ask));
    }
    *actions = allowed(std::mem::take(actions), mode, all);
    // Whoever is not here speaks for nobody: a player is somebody who came in and whose game says
    // where they are.
    let there: Vec<Player> = actions.peers.iter().filter(|p| p.has_valid_pose).map(player_of).collect();
    if all && mode != Mode::Door {
        let mut open = OPEN.lock().unwrap_or_else(|e| e.into_inner());
        open.hold(actions, &there, (mode, crate::hook::leonida_stars()), now);
    }
    let shared = std::mem::take(&mut actions.shared);
    if !shared.is_empty() {
        let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
        actions.shared = made.hold(shared, &there, crate::coop::local_peer_id(), now);
    }
    let mut bounds = BOUNDS.lock().unwrap_or_else(|e| e.into_inner());
    if mode == Mode::StoryGuest {
        let host = there.iter().find(|p| p.host).map(|p| p.at);
        bounds.hold(actions, host, crate::coop::is_story_mission_active(), now);
    } else if bounds.used {
        // (A black picture is left to `hook::leonida_tick`, which gives it back at the end.)
        *bounds = Bounds { black: bounds.black, ..Bounds::NEW };
    }
}

/// Another player of the session, where they are, and whether they are its host.
#[derive(Clone, Copy, Debug)]
struct Player {
    id: u32,
    at: [f32; 3],
    host: bool,
}

fn player_of(p: &RemotePeerRenderState) -> Player {
    let at = if p.in_vehicle { p.interp_veh_pos } else { p.interp_pos };
    Player { id: p.peer_id, at, host: p.is_host }
}

static OPEN: Mutex<Open> = Mutex::new(Open::NEW);

/// A session is over: nothing of its players is left for the next one.
pub(crate) fn forget() {
    *OPEN.lock().unwrap_or_else(|e| e.into_inner()) = Open::NEW;
}

/// Whether the host's black picture was on this player's screen when the story ended: told once.
pub(crate) fn left_black() -> bool {
    BOUNDS.lock().unwrap_or_else(|e| e.into_inner()).black.take().is_some()
}

/// The most messages of a step the player is shown.
const MAX_TOASTS: usize = 8;

/// A step with only what another player may do to this one's game: be there, with their vehicle,
/// their shots and what these do to the two of them; and the host's traffic, time and weather.
/// Everything is named here and the rest is a step's default: a field the engine gains later does
/// nothing until it is looked at and added.
///
/// A guest of the story gets the host's missions as well, and what each leaves in the save:
/// - `host_mission_objective`, `mission_feeds`, `mission_blips`: the marks, the objective and the
///   subtitles; taken away at the mission's end, nothing is left;
/// - `mission_lifecycle`, `mission_retry_flush`: where the mission is, and starting again from its
///   checkpoint beside the host ([`Bounds::retry`]): **where the player is** is saved;
/// - `story_mission_vehicles`, `seated_mission_occupants`, `mission_objects`, and the mission's
///   part of `world_sync_entities`: cars, people and things of this session, taken away with it;
///   a car the player keeps driving may be counted **as theirs** if the title saves it;
/// - `door_sync`: doors locked or unlocked near the host. The title keeps their state: **may be
///   left** in the save;
/// - `interior_pins`: rooms kept loaded; let go at the end, nothing is left;
/// - `screen_fades`: the host's black between two scenes, [`BLACK_MAX`] at most.
///
/// Beside these, the engine stops the guest's **own mission** (its checkpoint is lost), keeps new
/// ones from starting and puts the guest's own partner out of the way until the session ends.
///
/// `shared` is what the players make appear (`share.rs`), each their own things only and as many,
/// as near and as often as [`Made`] says.
///
/// Only with `all` shared ([`open`], which holds each to its limits), and why it does not go by
/// itself:
/// - `summon_pos`, `sync_wanted_level`, `party_*`, `chaos_stop`: pulls the player about, gives
///   wanted stars, effects and props;
/// - `partner_control`: puts the player anywhere at the host's word;
/// - `cutscene_*`, `script_cam_fallback`: a host could hold the camera;
/// - `story_enemy_hits`, `mission_veh_claims`: a guest's word about the host's missions;
/// - `world_npc_damage`, `world_veh_damage_from_guest`: a guest names any character or car of the
///   host's, a mission's too, and the host's player is blamed (stars, statistics). A guest's
///   shots are fired in the host's world anyway (`incoming_gunshots`);
/// - `synced_radio_station`: sets this player's own station;
/// - a clock that stands still and snow, of `world_env_sync`; and of `world_npc_combat_states`,
///   that a passer-by fights this player.
///
/// At the door ([`Mode::Door`]) only the engine's own work passes, whatever is shared.
fn allowed(mut from: CoopTickActions, mode: Mode, all: bool) -> CoopTickActions {
    if all {
        let more = open::opened(&mut from, mode);
        let kept = allowed(from, mode, false);
        return if mode == Mode::Door { kept } else { open::with(kept, more) };
    }
    // The engine's own step and its own characters to take away.
    let own = CoopTickActions {
        tick_dt_s: from.tick_dt_s,
        despawn_entities: from.despawn_entities,
        host_migrated_to: from.host_migrated_to,
        world_sync_clear: from.world_sync_clear,
        ..CoopTickActions::default()
    };
    if mode == Mode::Door {
        return own;
    }
    let together = matches!(mode, Mode::StoryHost | Mode::StoryGuest);
    let guest = mode == Mode::StoryGuest;
    let shared = CoopTickActions {
        toasts: from.toasts.into_iter().take(MAX_TOASTS).collect(),
        // The other players; in the story one of them has the partner's place.
        peers: from
            .peers
            .into_iter()
            .map(|p| RemotePeerRenderState {
                bind_to_story_partner: p.bind_to_story_partner && together,
                is_designated_story_partner: p.is_designated_story_partner && together,
                ..p
            })
            .collect(),
        events: from
            .events
            .into_iter()
            .filter(|e| player_event(&e.kind))
            .collect(),
        incoming_gunshots: from.incoming_gunshots,
        incoming_explosions: from.incoming_explosions,
        incoming_veh_damage: from.incoming_veh_damage,
        incoming_veh_ownership: from.incoming_veh_ownership,
        // Joining takes the player next to the host: once a session, asked for by joining.
        auto_teleport_pos: from.auto_teleport_pos,
        // The host's traffic and passers-by; its missions' cast only for a guest of the story.
        world_sync_entities: from.world_sync_entities.map(|mut all| {
            all.retain(|e| guest || !e.is_mission());
            all
        }),
        // Whether a passer-by is dead, what it wears and holds; not that it fights this player.
        world_npc_combat_states: from
            .world_npc_combat_states
            .into_iter()
            .map(|s| WorldNpcCombatStateCmd {
                flags: s.flags & WS_PED_FLAG_DEAD,
                ..s
            })
            .collect(),
        // Its time and weather. A stopped clock or snow would stay after the session.
        sync_clock: from.sync_clock,
        sync_weather: from.sync_weather,
        world_env_sync: from.world_env_sync.map(|e| WorldEnvSyncCmd {
            clock_paused: false,
            snow_active: false,
            ..e
        }),
        shared: from.shared,
        ..own
    };
    if !guest {
        return shared;
    }
    CoopTickActions {
        host_mission_objective: from.host_mission_objective,
        mission_feeds: from.mission_feeds,
        mission_blips: from.mission_blips,
        mission_lifecycle: from.mission_lifecycle,
        mission_retry_flush: from.mission_retry_flush,
        story_mission_vehicles: from.story_mission_vehicles,
        seated_mission_occupants: from.seated_mission_occupants,
        mission_objects: from.mission_objects,
        door_sync: from.door_sync,
        interior_pins: from.interior_pins,
        screen_fades: from.screen_fades,
        ..shared
    }
}

/// How far from the host's player what a mission brings may be, in metres.
const NEAR_HOST_M: f32 = 300.0;
/// How near the host has to be to the checkpoint a guest is taken to, and the partner's place to it.
const RETRY_NEAR_M: f32 = 100.0;
/// How long a checkpoint waits for the host to be there, and how long until the next one counts.
const RETRY_WAITS: Duration = Duration::from_secs(5);
const RETRY_EVERY: Duration = Duration::from_secs(10);
/// How long a host may keep a guest's screen black, how long after that it may not, and the least
/// time between two.
const BLACK_MAX: Duration = Duration::from_secs(10);
const BLACK_REST: Duration = Duration::from_secs(20);
const BLACK_EVERY: Duration = Duration::from_secs(3);

/// What a guest's game already took of the host's story: how much of what [`allowed`] lets
/// through counts.
struct Bounds {
    used: bool,
    /// The number of the last checkpoint looked at, of the last one that took the player along,
    /// and when that was.
    seen: u32,
    applied: u32,
    at: Option<Instant>,
    /// A checkpoint the host is not at yet, and since when it waits.
    waits: Option<(MissionLifecycleCmd, Instant)>,
    /// Since when the host has the screen black, when it last began, and until when it may not.
    black: Option<Instant>,
    last_black: Option<Instant>,
    rest: Option<Instant>,
}

static BOUNDS: Mutex<Bounds> = Mutex::new(Bounds::NEW);

impl Bounds {
    const NEW: Bounds = Bounds {
        used: false,
        seen: 0,
        applied: 0,
        at: None,
        waits: None,
        black: None,
        last_black: None,
        rest: None,
    };

    /// `actions` of a guest of the story: things only near the `host`'s player and during a
    /// `mission` of theirs, one checkpoint at a time, and no black screen for long.
    fn hold(
        &mut self,
        actions: &mut CoopTickActions,
        host: Option<[f32; 3]>,
        mission: bool,
        now: Instant,
    ) {
        self.used = true;
        let near = |pos: [f32; 3]| mission && host.is_some_and(|h| within(h, pos, NEAR_HOST_M));
        actions.story_mission_vehicles.retain(|v| near(v.pos));
        actions.interior_pins.retain(|p| !p.pin || near(p.interior_pos));
        if let Some(all) = &mut actions.mission_objects {
            all.retain(|o| near(o.pos));
        }
        if let Some(all) = &mut actions.door_sync {
            all.retain(|d| near(d.pos));
        }
        if !mission {
            // What takes them away still passes.
            actions.mission_feeds.retain(|f| f.line1.is_empty() && f.body.is_empty());
            actions.mission_blips = actions.mission_blips.take().filter(Vec::is_empty);
            actions.seated_mission_occupants =
                actions.seated_mission_occupants.take().filter(Vec::is_empty);
        }
        for feed in &mut actions.mission_feeds {
            feed.line1 = plain(&feed.line1);
            feed.body = plain(&feed.body);
        }
        for blip in actions.mission_blips.iter_mut().flatten() {
            blip.name = plain(&blip.name);
        }
        actions.mission_lifecycle = self.retry(actions.mission_lifecycle.take(), host, now);
        self.fade(&mut actions.screen_fades, mission, now);
    }

    /// Where the host's mission is, with a new checkpoint number only when the guest may be taken
    /// there: once the host's player is there, and not twice in [`RETRY_EVERY`].
    fn retry(
        &mut self,
        cmd: Option<MissionLifecycleCmd>,
        host: Option<[f32; 3]>,
        now: Instant,
    ) -> Option<MissionLifecycleCmd> {
        let mut out = None;
        if let Some(cmd) = cmd {
            if cmd.active && cmd.mission_retry_seq > self.seen {
                self.waits = Some((cmd, now));
            } else {
                if !cmd.active {
                    self.waits = None;
                }
                out = Some(MissionLifecycleCmd { mission_retry_seq: self.applied, ..cmd });
            }
        }
        let Some((cmd, since)) = self.waits else { return out };
        let there = host.is_some_and(|h| within(h, cmd.host_pos, RETRY_NEAR_M));
        let rested = self.at.is_none_or(|at| now.saturating_duration_since(at) >= RETRY_EVERY);
        if there && rested {
            (self.seen, self.applied) = (cmd.mission_retry_seq, cmd.mission_retry_seq);
            (self.at, self.waits) = (Some(now), None);
            let partner = within(cmd.host_pos, cmd.partner_pos, RETRY_NEAR_M);
            return Some(MissionLifecycleCmd {
                partner_pos: if partner { cmd.partner_pos } else { [0.0; 3] },
                partner_veh_nid: if partner { cmd.partner_veh_nid } else { 0 },
                ..cmd
            });
        }
        if now.saturating_duration_since(since) >= RETRY_WAITS {
            // Not taken along: only where the mission is.
            self.seen = cmd.mission_retry_seq;
            self.waits = None;
            return Some(MissionLifecycleCmd { mission_retry_seq: self.applied, ..cmd });
        }
        out
    }

    fn fade(&mut self, fades: &mut Vec<ScreenFadeCmd>, mission: bool, now: Instant) {
        let since = |at: Option<Instant>| at.map(|at| now.saturating_duration_since(at));
        fades.retain(|f| {
            if f.fade_in {
                return self.black.take().is_some();
            }
            let often = since(self.last_black).is_some_and(|d| d < BLACK_EVERY)
                || self.rest.is_some_and(|until| now < until);
            if !mission || often || self.black.is_some() {
                return false;
            }
            (self.black, self.last_black) = (Some(now), Some(now));
            true
        });
        if since(self.black).is_some_and(|d| d >= BLACK_MAX) {
            (self.black, self.rest) = (None, Some(now + BLACK_REST));
            fades.push(ScreenFadeCmd { fade_in: true, duration_ms: 400, hold_faded: false });
        }
    }
}

/// The most things of a kind one player may have in this game, and all of them together. The F4 menu
/// makes one vehicle at a time and places 20 objects; a map a host of the original engine sends has
/// more.
const fn most(kind: ThingKind) -> (usize, usize) {
    match kind {
        ThingKind::Vehicle => (3, 12),
        ThingKind::Object => (80, 160),
        ThingKind::Person => (20, 40),
        ThingKind::Weapon => (6, 24),
    }
}

/// How far from the player who makes it a thing may be, in metres.
const MADE_NEAR_M: f32 = 150.0;
/// A thing its maker went away from may still roll or fall: this fast, in metres a second, and this
/// far at once.
const ROLLS_M_S: f32 = 60.0;
const ROLLS_M: f32 = 5.0;
/// New things of one player: so many at once, then one more each so many seconds.
const NEW_AT_ONCE: f32 = 8.0;
const NEW_EVERY_S: f32 = 1.5;

/// A thing another player has here.
#[derive(Clone, Copy, Debug)]
struct Known {
    owner: u32,
    kind: ThingKind,
    id: u16,
    model: u64,
    pos: [f32; 3],
    at: Instant,
}

/// So many of something at once, then one more each while.
#[derive(Clone, Copy, Debug)]
struct Bucket {
    left: f32,
    at: Instant,
}

impl Bucket {
    /// Counts one; false when there were too many lately.
    fn take(&mut self, most: f32, every_s: f32, now: Instant) -> bool {
        let gained = now.saturating_duration_since(self.at).as_secs_f32() / every_s;
        (self.left, self.at) = ((self.left + gained).min(most), now);
        let may = self.left >= 1.0;
        self.left -= if may { 1.0 } else { 0.0 };
        may
    }
}

/// A gift of a player's, said again until it is answered.
#[derive(Clone, Copy, Debug)]
struct Offered {
    by: u32,
    id: u16,
    at: Instant,
}

/// New gifts of one player: so many at once, then one more each so many seconds; and how long one
/// is the same one said again.
const OFFERS_AT_ONCE: f32 = 3.0;
const OFFER_EVERY_S: f32 = 4.0;
const OFFER_KNOWN: Duration = Duration::from_secs(30);
/// The most of a gift: the rounds with a weapon, and what the title lets a player carry in dollars.
const MOST_ROUNDS: u32 = 500;
const MOST_DOLLARS: u32 = 20_000;

/// A gift as it can be given, or none. It stays a question: `crate::gifts` waits for this player's
/// yes, and the weapon is looked for in the title's own list then.
fn giveable(offer: Offer) -> Option<Offer> {
    let Offer { kind, item, amount } = offer;
    let plain = Offer { kind, item: 0, amount: 0 };
    match kind {
        OfferKind::Weapon if item != 0 => Some(Offer { item, amount: amount.clamp(1, MOST_ROUNDS), ..plain }),
        OfferKind::Money if amount != 0 => Some(Offer { amount: amount.min(MOST_DOLLARS), ..plain }),
        OfferKind::Health | OfferKind::Come => Some(plain),
        // Nothing of the title's is known to give these.
        OfferKind::Weapon | OfferKind::Money | OfferKind::Ammo | OfferKind::Armour | OfferKind::Bag => None,
    }
}

/// What the other players' things in this game are held to, whatever their packets say.
struct Made {
    known: Vec<Known>,
    /// What each player may make now, and give.
    new: Vec<(u32, Bucket)>,
    gifts: Vec<(u32, Bucket)>,
    offered: Vec<Offered>,
}

static MADE: Mutex<Made> = Mutex::new(Made::NEW);

impl Made {
    const NEW: Made = Made { known: Vec::new(), new: Vec::new(), gifts: Vec::new(), offered: Vec::new() };

    /// Of what `players` say, by where they are: their own things, no more of them than [`most`],
    /// made near them and not all at once. One that is said to be where it cannot be stays where it
    /// was. Gifts and answers for `me` only.
    fn hold(&mut self, said: Vec<SharedCmd>, players: &[Player], me: u32, now: Instant) -> Vec<SharedCmd> {
        let here = |id: u32| players.iter().any(|p| p.id == id);
        self.known.retain(|k| here(k.owner));
        self.new.retain(|n| here(n.0));
        self.gifts.retain(|g| here(g.0));
        self.offered.retain(|o| here(o.by) && now.saturating_duration_since(o.at) < OFFER_KNOWN);
        said.into_iter()
            .filter_map(|cmd| {
                let maker = players.iter().find(|p| p.id == cmd.peer_id)?;
                let msg = match cmd.msg {
                    ShareMsg::Things { kind, things } => {
                        ShareMsg::Things { kind, things: self.things(*maker, kind, things, now) }
                    }
                    ShareMsg::Offer { to, id, offer } if to == me => {
                        let offer = giveable(offer).filter(|_| self.may_offer(maker.id, id, now))?;
                        ShareMsg::Offer { to, id, offer }
                    }
                    ShareMsg::Answer { to, .. } if to == me => cmd.msg,
                    // For one of this player's weapons on the ground, and the owner's word on one
                    // this player asked for: `crate::gifts` and the hook look whether it is so.
                    ShareMsg::Take { owner, .. } if owner == me => cmd.msg,
                    ShareMsg::Taken { by, .. } if by == me => cmd.msg,
                    // For another player.
                    ShareMsg::Offer { .. }
                    | ShareMsg::Answer { .. }
                    | ShareMsg::Take { .. }
                    | ShareMsg::Taken { .. } => return None,
                };
                Some(SharedCmd { msg, ..cmd })
            })
            .collect()
    }

    fn things(
        &mut self,
        Player { id: owner, at: place, .. }: Player,
        kind: ThingKind,
        said: Vec<Thing>,
        now: Instant,
    ) -> Vec<Thing> {
        let (own, all) = most(kind);
        let of = |k: &Known| (k.owner, k.kind) == (owner, kind);
        let others = self.known.iter().filter(|k| k.kind == kind && !of(k)).count();
        let room = own.min(all.saturating_sub(others));
        let mut kept: Vec<Known> = Vec::new();
        let mut out = Vec::new();
        for mut t in said {
            let named = t.model != 0 || kind == ThingKind::Weapon;
            if out.len() >= room || !named || kept.iter().any(|k| k.id == t.id) {
                continue;
            }
            let was = self.known.iter().find(|k| of(k) && (k.id, k.model) == (t.id, t.model)).copied();
            let near = within(place, t.pos, MADE_NEAR_M);
            match was {
                Some(was) if !near => {
                    let since = now.saturating_duration_since(was.at).as_secs_f32().min(2.0);
                    if !within(was.pos, t.pos, ROLLS_M + ROLLS_M_S * since) {
                        (t.pos, t.vel) = (was.pos, [0.0; 3]);
                    }
                }
                None if !near || !self.may_make(owner, now) => continue,
                _ => {}
            }
            // (What lies on the ground goes with the same limit as what is given.)
            t.amount = t.amount.min(MOST_ROUNDS as u16);
            kept.push(Known { owner, kind, id: t.id, model: t.model, pos: t.pos, at: now });
            out.push(t);
        }
        self.known.retain(|k| !of(k));
        self.known.extend(kept);
        out
    }

    /// Counts one new thing of `owner`'s; false when they made too many lately.
    fn may_make(&mut self, owner: u32, now: Instant) -> bool {
        bucket(&mut self.new, owner, NEW_AT_ONCE, now).take(NEW_AT_ONCE, NEW_EVERY_S, now)
    }

    /// Counts a gift the first time it is said.
    fn may_offer(&mut self, by: u32, id: u16, now: Instant) -> bool {
        if let Some(known) = self.offered.iter_mut().find(|o| (o.by, o.id) == (by, id)) {
            known.at = now;
            return true;
        }
        let may = bucket(&mut self.gifts, by, OFFERS_AT_ONCE, now).take(OFFERS_AT_ONCE, OFFER_EVERY_S, now);
        if may {
            self.offered.push(Offered { by, id, at: now });
        }
        may
    }
}

/// The one of player `id`, full when they had none.
fn bucket(all: &mut Vec<(u32, Bucket)>, id: u32, full: f32, now: Instant) -> &mut Bucket {
    let i = all.iter().position(|b| b.0 == id).unwrap_or_else(|| {
        all.push((id, Bucket { left: full, at: now }));
        all.len() - 1
    });
    &mut all[i].1
}

fn within(a: [f32; 3], b: [f32; 3], metres: f32) -> bool {
    // (Not a number is not near.)
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2) <= metres * metres
}

/// The host's words as the title may show them: its own short tokens (`~r~`) stay, its tags
/// (`<img ...>`) and anything longer do not.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['<', '>', '~']) {
        out.push_str(&rest[..at]);
        let mark = rest.as_bytes()[at];
        rest = &rest[at + 1..];
        if mark == b'<' {
            rest = rest.find('>').map_or("", |end| &rest[end + 1..]);
        } else if mark == b'~'
            && let Some(end) = rest.find('~')
            && (1..=32).contains(&end)
            && rest[..end].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            out.push('~');
            out.push_str(&rest[..=end]);
            rest = &rest[end + 1..];
        }
    }
    out.push_str(rest);
    out
}

/// The events that are something a player does, as [`crate::hook`] shows them.
fn player_event(kind: &CoopEventKind) -> bool {
    matches!(
        kind,
        CoopEventKind::Explosion { .. }
            | CoopEventKind::WeaponShot { .. }
            | CoopEventKind::DamageHit { .. }
            | CoopEventKind::EmoteTrigger { .. }
    )
}

// The switch is one for the process and the engine's own tests run beside these: never set here.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::coop::*;

    #[test]
    fn money_vehicles_and_teleports_from_outside_are_refused_and_leaving_is_not() {
        assert!(!runs(&MainThreadCmd::ServerSetCash { cash: 0, bank: 0 }));
        assert!(!runs(&MainThreadCmd::ServerSpawnVehicle {
            model_hash32: 1,
            pos: [0.0; 3],
            heading_deg: 0.0
        }));
        assert!(!runs(&MainThreadCmd::TeleportSafe([0.0; 3])));
        assert!(!runs(&MainThreadCmd::TeleportExact3D([0.0; 3])));
        assert!(runs(&MainThreadCmd::CoopLeaveLobby));
    }

    fn entity(net_id: u32, flags: u8) -> WorldSyncEntity {
        WorldSyncEntity {
            net_id,
            is_veh: true,
            model_hash: 1,
            pos: [1.0; 3],
            heading_deg: 0.0,
            vel: [0.0; 3],
            flags,
        }
    }

    fn event(kind: CoopEventKind) -> CoopEvent {
        CoopEvent { peer_id: 7, kind }
    }

    const AT: [f32; 3] = [500.0, 500.0, 20.0];

    /// Everything a host, a guest or a packet can put in a step, all at once. Every field is
    /// named, without `..`: a new one does not compile until it is filled here, and looked at
    /// below.
    fn hostile() -> CoopTickActions {
        let at = AT;
        CoopTickActions {
            peers: vec![],
            despawn_entities: vec![0x2_0000],
            sync_clock: Some((3, 4)),
            sync_weather: Some(5),
            events: vec![
                event(CoopEventKind::SummonAll { pos: at }),
                event(CoopEventKind::ServerSetCash { cash: 0, bank: 0 }),
                event(CoopEventKind::EmoteTrigger { anim_id: 1 }),
                event(CoopEventKind::Explosion { pos: at, tag: 0 }),
            ],
            world_sync_entities: Some(vec![entity(1, 0), entity(2, WORLD_ENT_FLAG_MISSION)]),
            world_sync_clear: true,
            auto_teleport_pos: Some(("Host".into(), at)),
            summon_pos: Some(("Host".into(), at)),
            story_enemy_hits: vec![StoryEnemyHitCmd {
                model_hash: 1,
                pos: at,
                damage: 500.0,
                lethal: true,
                weapon_hash: 1,
            }],
            story_mission_vehicles: vec![StoryMissionVehCmd {
                model_hash: 1,
                pos: at,
                heading: 0.0,
                net_tag: 9,
            }],
            party_chaos_events: vec![PartyChaosCmd {
                event_id: 1,
                seed: 1,
                duration_ms: u32::MAX,
                interval_ms: 1,
            }],
            party_spooner_batches: vec![PartySpoonerBatchCmd {
                clear_existing: true,
                props: vec![],
            }],
            sync_wanted_level: Some(6),
            cutscene_paused: true,
            toasts: vec![("a".into(), "b".into()); 500],
            world_npc_damage: vec![WorldNpcDamageCmd {
                attacker_peer_id: 7,
                net_ent_id: 1,
                damage: 500.0,
                weapon_hash: 1,
                lethal: true,
            }],
            world_npc_combat_states: vec![WorldNpcCombatStateCmd {
                net_ent_id: 1,
                weapon_hash: 1,
                health_pct: 50,
                flags: 0xFF,
                outfit_hash: 1,
            }],
            tick_dt_s: 0.05,
            cutscene_cmd: Some(CoopCutsceneCmd::Stop { scene_hash: 1 }),
            synced_radio_station: Some(1),
            incoming_gunshots: vec![IncomingGunshotCmd::default()],
            incoming_explosions: vec![IncomingExplosionCmd::default()],
            host_mission_objective: Some(CoopMissionObjective::default()),
            incoming_veh_damage: vec![IncomingVehDamageCmd::default()],
            incoming_veh_ownership: vec![IncomingVehOwnershipCmd::default()],
            host_migrated_to: Some((7, "Guest".into())),
            mission_veh_claims: vec![(7, 1, 0)],
            world_veh_damage_from_guest: vec![(1, 1000.0, 0xFF)],
            cutscene_skip_triggered: true,
            chaos_stop: true,
            mission_retry_flush: true,
            mission_lifecycle: Some(MissionLifecycleCmd {
                active: true,
                mission_retry_seq: u32::MAX,
                host_pos: [9000.0; 3],
                partner_pos: [-9000.0; 3],
                ..MissionLifecycleCmd::default()
            }),
            partner_control: vec![PartnerControlCmd::default()],
            mission_feeds: vec![MissionFeedCmd::default()],
            mission_blips: Some(vec![]),
            door_sync: Some(vec![]),
            interior_pins: vec![InteriorPinCmd::default()],
            mission_objects: Some(vec![]),
            screen_fades: vec![
                ScreenFadeCmd { fade_in: false, duration_ms: u32::MAX, hold_faded: true };
                9
            ],
            script_cam_fallback: Some(ScriptCamFallbackCmd::default()),
            world_env_sync: Some(WorldEnvSyncCmd {
                weather_id: 3,
                hour: 5,
                minute: 6,
                snow_active: true,
                clock_paused: true,
                rain_level: 0.5,
            }),
            seated_mission_occupants: Some(vec![]),
            shared: vec![things(7, ThingKind::Vehicle, vec![Thing { model: 1, pos: at, ..Thing::default() }])],
        }
    }

    fn things(peer_id: u32, kind: ThingKind, things: Vec<Thing>) -> SharedCmd {
        SharedCmd { peer_id, msg: ShareMsg::Things { kind, things } }
    }

    /// What is left of [`hostile`] in `mode`: looked at field by field, each named again, so that
    /// what a new one becomes in every mode has to be written down here.
    fn check(mode: Mode) {
        // At the door it is the same with everything shared: this player has not come in yet.
        let all = mode == Mode::Door;
        let CoopTickActions {
            peers,
            despawn_entities,
            sync_clock,
            sync_weather,
            events,
            world_sync_entities,
            world_sync_clear,
            auto_teleport_pos,
            summon_pos,
            story_enemy_hits,
            story_mission_vehicles,
            party_chaos_events,
            party_spooner_batches,
            sync_wanted_level,
            cutscene_paused,
            toasts,
            world_npc_damage,
            world_npc_combat_states,
            tick_dt_s,
            cutscene_cmd,
            synced_radio_station,
            incoming_gunshots,
            incoming_explosions,
            host_mission_objective,
            incoming_veh_damage,
            incoming_veh_ownership,
            host_migrated_to,
            mission_veh_claims,
            world_veh_damage_from_guest,
            cutscene_skip_triggered,
            chaos_stop,
            mission_retry_flush,
            mission_lifecycle,
            partner_control,
            mission_feeds,
            mission_blips,
            door_sync,
            interior_pins,
            mission_objects,
            screen_fades,
            script_cam_fallback,
            world_env_sync,
            seated_mission_occupants,
            shared,
        } = allowed(hostile(), mode, all);

        // In no mode, not everything being shared: money, stars, effects, props, being pulled or put somewhere, the camera, a
        // guest's word on the host's people and cars, the radio.
        assert!(summon_pos.is_none() && sync_wanted_level.is_none() && partner_control.is_empty());
        assert!(story_enemy_hits.is_empty() && mission_veh_claims.is_empty());
        assert!(party_chaos_events.is_empty() && party_spooner_batches.is_empty() && !chaos_stop);
        assert!(!cutscene_paused && cutscene_cmd.is_none() && !cutscene_skip_triggered);
        assert!(script_cam_fallback.is_none() && synced_radio_station.is_none());
        assert!(world_npc_damage.is_empty() && world_veh_damage_from_guest.is_empty());

        // The host's missions: a guest who agreed to them, and nobody else.
        let open = usize::from(mode == Mode::StoryGuest);
        assert_eq!(usize::from(host_mission_objective.is_some()), open);
        assert_eq!(usize::from(mission_lifecycle.is_some()), open);
        assert_eq!(usize::from(mission_retry_flush), open);
        assert_eq!((mission_feeds.len(), story_mission_vehicles.len()), (open, open));
        assert_eq!(usize::from(mission_blips.is_some()), open);
        assert_eq!(usize::from(mission_objects.is_some()), open);
        assert_eq!(usize::from(seated_mission_occupants.is_some()), open);
        assert_eq!((usize::from(door_sync.is_some()), interior_pins.len()), (open, open));
        assert_eq!(screen_fades.len(), 9 * open);

        // The engine's own work, always.
        assert!(despawn_entities == [0x2_0000] && tick_dt_s == 0.05);
        assert!(world_sync_clear && host_migrated_to.is_some());

        // The players, their vehicles and shots, the traffic, the time and the weather: not
        // before the door is passed.
        let there = usize::from(mode != Mode::Door);
        assert!(peers.is_empty());
        assert_eq!(sync_clock.is_some(), there == 1);
        assert_eq!(sync_weather.is_some(), there == 1);
        assert_eq!((incoming_gunshots.len(), incoming_explosions.len()), (there, there));
        assert_eq!((incoming_veh_damage.len(), incoming_veh_ownership.len()), (there, there));
        assert_eq!(auto_teleport_pos.is_some(), there == 1);
        assert_eq!(toasts.len(), MAX_TOASTS * there);
        assert_eq!(shared.len(), there);
        let kinds: Vec<_> = events.into_iter().map(|e| e.kind).collect();
        let traffic: Vec<_> = world_sync_entities.iter().flatten().map(|e| e.net_id).collect();
        if mode == Mode::Door {
            assert!(kinds.is_empty() && traffic.is_empty() && world_sync_entities.is_none());
            assert!(world_npc_combat_states.is_empty() && world_env_sync.is_none());
            return;
        }
        assert!(matches!(
            kinds[..],
            [CoopEventKind::EmoteTrigger { .. }, CoopEventKind::Explosion { .. }]
        ));
        assert_eq!(traffic, if open == 1 { vec![1, 2] } else { vec![1] }, "{mode:?}");
        assert_eq!(world_npc_combat_states[0].flags, WS_PED_FLAG_DEAD);
        let env = world_env_sync.expect("the time and the weather");
        assert_eq!((env.weather_id, env.hour, env.minute), (3, 5, 6));
        assert!(!env.clock_paused && !env.snow_active, "these would stay");
    }

    /// With everything shared the rest comes too, what is the story's in the story only; [`open`]
    /// holds it to its limits. Money and what a server says never do.
    #[test]
    fn with_everything_shared_the_rest_passes_where_it_belongs() {
        for mode in [Mode::Free, Mode::StoryHost, Mode::StoryGuest] {
            let a = allowed(hostile(), mode, true);
            assert!(a.summon_pos.is_some() && a.sync_wanted_level.is_some() && a.chaos_stop);
            assert!(a.party_chaos_events.len() == 1 && a.party_spooner_batches.len() == 1);
            assert!(a.synced_radio_station.is_some() && a.world_env_sync.is_some_and(|e| e.snow_active));
            assert!(a.world_npc_damage.len() == 1 && a.world_veh_damage_from_guest.len() == 1);
            let (guest, host) = (mode == Mode::StoryGuest, mode == Mode::StoryHost);
            assert_eq!((a.cutscene_cmd.is_some(), a.script_cam_fallback.is_some()), (guest, guest));
            assert_eq!((a.partner_control.len() == 1, a.mission_lifecycle.is_some()), (guest, guest));
            assert_eq!((a.story_enemy_hits.len() == 1, a.mission_veh_claims.len() == 1), (host, host));
            assert_eq!(a.cutscene_paused, guest || host);
            assert!(a.events.iter().all(|e| player_event(&e.kind)), "{mode:?}");
            // What passes anyway passes as before.
            assert!(a.sync_clock.is_some() && a.shared.len() == 1 && a.toasts.len() == MAX_TOASTS);
        }
    }

    #[test]
    fn of_a_hostile_step_only_the_shared_world_is_left() {
        check(Mode::Free);
    }

    #[test]
    fn at_the_door_a_hostile_step_does_nothing() {
        check(Mode::Door);
    }

    #[test]
    fn a_guests_hostile_step_does_nothing_more_to_the_storys_host() {
        check(Mode::StoryHost);
    }

    #[test]
    fn a_host_gives_its_missions_to_a_guest_who_agreed_and_nothing_else() {
        check(Mode::StoryGuest);
    }

    const HOST: [f32; 3] = [520.0, 480.0, 21.0];

    fn seconds(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn a_missions_things_are_near_the_host_and_only_during_a_mission() {
        let far = [AT[0] + 2.0 * NEAR_HOST_M, AT[1], AT[2]];
        let step = || {
            let at = |pos| StoryMissionVehCmd { model_hash: 1, pos, heading: 0.0, net_tag: 9 };
            let object = |pos| SyncedMissionObject {
                net_id: 1,
                model_hash64: 1,
                pos,
                quat: [0.0, 0.0, 0.0, 1.0],
                flags: 0,
            };
            let door = |pos| SyncedDoorEntry {
                door_key: 1,
                pos,
                model_hash: 1,
                is_locked: true,
                open_ratio_q8: 0,
            };
            let pin = |interior_pos, pin| InteriorPinCmd { interior_pos, interior_hash: 1, pin };
            let feed = |body: &str| MissionFeedCmd { body: body.into(), ..Default::default() };
            CoopTickActions {
                story_mission_vehicles: vec![at(AT), at(far), at([f32::NAN; 3])],
                mission_objects: Some(vec![object(AT), object(far)]),
                door_sync: Some(vec![door(AT), door(far)]),
                interior_pins: vec![pin(AT, true), pin(far, true), pin(far, false)],
                mission_feeds: vec![feed("go"), feed("")],
                mission_blips: Some(vec![]),
                ..CoopTickActions::default()
            }
        };
        let now = Instant::now();
        let left = |host, mission| {
            let mut a = step();
            let mut b = Bounds::NEW;
            b.hold(&mut a, host, mission, now);
            let objects = a.mission_objects.expect("still said, to take them away").len();
            let doors = a.door_sync.map_or(0, |d| d.len());
            assert!(a.mission_blips.is_some());
            let feeds = a.mission_feeds.len();
            (a.story_mission_vehicles.len(), objects, doors, a.interior_pins.len(), feeds)
        };
        assert_eq!(left(Some(HOST), true), (1, 1, 1, 2, 2));
        assert_eq!(left(Some(HOST), false), (0, 0, 0, 1, 1), "no mission: only taking away");
        assert_eq!(left(None, true), (0, 0, 0, 1, 2), "the host is nowhere");
    }

    /// This player's own number.
    const ME: u32 = 1;

    #[test]
    fn a_gift_is_for_this_player_one_that_can_be_given_and_not_all_the_time() {
        let there = [Player { id: 7, at: AT, host: true }];
        let start = Instant::now();
        let offer = |to, id, kind, item, amount| SharedCmd {
            peer_id: 7,
            msg: ShareMsg::Offer { to, id, offer: Offer { kind, item, amount } },
        };
        let one = |m: &mut Made, cmd: SharedCmd, at| match m.hold(vec![cmd], &there, ME, at).pop().map(|c| c.msg) {
            Some(ShareMsg::Offer { offer, .. }) => Some((offer.item, offer.amount)),
            None => None,
            other => panic!("{other:?}"),
        };
        let new = || Made::NEW;
        let fresh = |cmd| one(&mut new(), cmd, start);
        use OfferKind::*;
        use menyoo_mp_proto::Reply;
        assert_eq!(fresh(offer(ME, 1, Money, u32::MAX, u32::MAX)), Some((0, MOST_DOLLARS)));
        assert_eq!(fresh(offer(ME, 1, Weapon, 77, u32::MAX)), Some((77, MOST_ROUNDS)));
        assert_eq!(fresh(offer(ME, 1, Come, 5, 5)), Some((0, 0)));
        for no in [
            offer(2, 1, Money, 0, 5),
            offer(ME, 1, Money, 0, 0),
            offer(ME, 1, Weapon, 0, 5),
            offer(ME, 1, Bag, 5, 5),
            SharedCmd { peer_id: 9, ..offer(ME, 1, Money, 0, 5) },
        ] {
            assert_eq!(fresh(no.clone()), None, "{no:?}");
        }
        // Another each time: a few, then one each while; the same one said again always passes.
        let mut m = Made::NEW;
        let at = |i: u16| start + Duration::from_millis(u64::from(i) * 50);
        let passed = (1..=100).filter(|i| one(&mut m, offer(ME, *i, Money, 0, 5), at(*i)).is_some()).count();
        assert_eq!(passed, 4, "in five seconds");
        assert!((101..=200).all(|i| one(&mut m, offer(ME, 1, Money, 0, 5), at(i)).is_some()));
        // Only what is said to this player.
        let of = |msg| SharedCmd { peer_id: 7, msg };
        let rest = vec![
            of(ShareMsg::Take { owner: 2, id: 1 }),
            of(ShareMsg::Taken { by: 2, id: 1 }),
            of(ShareMsg::Answer { to: 2, id: 1, reply: Reply::Yes }),
            of(ShareMsg::Take { owner: ME, id: 1 }),
            of(ShareMsg::Taken { by: ME, id: 1 }),
            of(ShareMsg::Answer { to: ME, id: 1, reply: Reply::Yes }),
        ];
        assert_eq!(new().hold(rest.clone(), &there, ME, start), rest[3..]);
    }

    #[test]
    fn a_player_makes_things_near_them_few_and_not_all_at_once() {
        const MAKER: [f32; 3] = [500.0, 500.0, 20.0];
        let player = |id| Player { id, at: MAKER, host: false };
        let there = [player(7), player(8)];
        let start = Instant::now();
        let thing = |id: u16, x: f32| Thing { id, model: 1, pos: [500.0 + x, 500.0, 20.0], ..Thing::default() };
        let new = || Made::NEW;
        let ids = |out: &[SharedCmd]| match out {
            [] => None,
            [SharedCmd { msg: ShareMsg::Things { things, .. }, .. }] => {
                Some(things.iter().map(|t| t.id).collect::<Vec<_>>())
            }
            other => panic!("{other:?}"),
        };
        let vehicle = ThingKind::Vehicle;
        // Someone who is not in the session, or not seen yet, has nothing.
        assert_eq!(ids(&new().hold(vec![things(9, vehicle, vec![thing(1, 0.0)])], &there, ME, start)), None);
        // Too many, too far, no model, the same number twice.
        let mut m = new();
        let no_model = Thing { model: 0, ..thing(3, 0.0) };
        let nowhere = Thing { pos: [f32::NAN; 3], ..thing(9, 0.0) };
        let said = vec![
            thing(1, 0.0),
            thing(1, 5.0),
            thing(2, 9_000.0),
            no_model,
            nowhere,
            thing(4, 1.0),
            thing(5, 2.0),
            thing(6, 3.0),
        ];
        assert_eq!(ids(&m.hold(vec![things(7, vehicle, said)], &there, ME, start)), Some(vec![1, 4, 5]));
        // Said again they stay; an empty list always passes: it takes them away.
        let again = |m: &mut Made, at| ids(&m.hold(vec![things(7, vehicle, vec![thing(1, 0.0)])], &there, ME, at));
        assert_eq!(again(&mut m, start), Some(vec![1]));
        assert_eq!(ids(&m.hold(vec![things(7, vehicle, vec![])], &there, ME, start)), Some(vec![]));
        // One after the other without an end: a few, then one each while.
        let mut m = new();
        let made = (1..=100u16)
            .filter(|i| {
                let list = vec![things(7, vehicle, vec![thing(*i, 0.0)])];
                ids(&m.hold(list, &there, ME, start + Duration::from_millis(u64::from(*i) * 30))) == Some(vec![*i])
            })
            .count();
        assert!((9..=10).contains(&made), "{made} in three seconds");
        // Everybody's together.
        let mut m = new();
        let crowd: Vec<Player> = (1..=9).map(player).collect();
        for Player { id, .. } in &crowd {
            let three = (1..=3).map(|i| thing(i, 0.0)).collect();
            m.hold(vec![things(*id, vehicle, three)], &crowd, ME, start);
        }
        assert_eq!(m.known.len(), most(vehicle).1);
        // The players who left leave room.
        m.hold(vec![things(9, vehicle, vec![thing(1, 0.0)])], &crowd[8..], ME, start);
        assert_eq!(m.known.len(), 1);
    }

    #[test]
    fn a_thing_stays_where_it_was_when_its_maker_puts_it_where_it_cannot_be() {
        let start = Instant::now();
        let at = |m: &mut Made, place: [f32; 3], x: f32, now| {
            let thing = Thing { model: 1, pos: [x, 0.0, 0.0], vel: [9.0; 3], ..Thing::default() };
            let there = [Player { id: 7, at: place, host: false }];
            let out = m.hold(vec![things(7, ThingKind::Vehicle, vec![thing])], &there, ME, now);
            match &out[0].msg {
                ShareMsg::Things { things, .. } => things.first().map(|t| t.pos[0]),
                _ => None,
            }
        };
        let mut m = Made::NEW;
        assert_eq!(at(&mut m, [0.0; 3], 10.0, start), Some(10.0));
        // Its maker is far away now: it may roll on, not jump to another player.
        let away = [5_000.0, 0.0, 0.0];
        assert_eq!(at(&mut m, away, 12.0, start + seconds(1)), Some(12.0));
        assert_eq!(at(&mut m, away, 4_000.0, start + seconds(2)), Some(12.0));
        assert_eq!(at(&mut m, away, 5_010.0, start + seconds(3)), Some(5_010.0), "beside its maker again");
    }

    #[test]
    fn a_checkpoint_takes_the_guest_beside_the_host_and_not_at_will() {
        let start = Instant::now();
        let cmd = |seq, host_pos, partner_pos| {
            Some(MissionLifecycleCmd {
                active: true,
                mission_retry_seq: seq,
                host_pos,
                partner_pos,
                partner_veh_nid: 5,
                ..MissionLifecycleCmd::default()
            })
        };
        let mut b = Bounds::NEW;
        // The mission begins, no checkpoint yet.
        assert_eq!(b.retry(cmd(0, HOST, HOST), Some(HOST), start).unwrap().mission_retry_seq, 0);
        // Somewhere the host is not: never.
        let away = [9000.0, 9000.0, 0.0];
        assert!(b.retry(cmd(1, away, away), Some(HOST), start).is_none());
        let after = b.retry(None, Some(HOST), start + RETRY_WAITS).unwrap();
        assert_eq!(after.mission_retry_seq, 0, "only where the mission is");
        let same = b.retry(cmd(1, away, away), Some(away), start + RETRY_WAITS).unwrap();
        assert_eq!(same.mission_retry_seq, 0, "that one is over");
        // Where the host arrives a moment later: then. The partner's place far from it does not
        // count.
        let t = start + seconds(20);
        assert!(b.retry(cmd(2, away, HOST), Some(HOST), t).is_none());
        let there = b.retry(None, Some(away), t + seconds(1)).unwrap();
        assert_eq!((there.mission_retry_seq, there.host_pos), (2, away));
        assert_eq!((there.partner_pos, there.partner_veh_nid), ([0.0; 3], 0));
        // Again at once: not before a while.
        assert!(b.retry(cmd(3, away, away), Some(away), t + seconds(2)).is_none());
        let late = b.retry(None, Some(away), t + seconds(8)).unwrap();
        assert_eq!(late.mission_retry_seq, 2, "dropped");
        let next = b.retry(cmd(4, away, away), Some(away), t + seconds(20)).unwrap();
        assert_eq!((next.mission_retry_seq, next.partner_pos), (4, away));
        // Its end always passes.
        let end = MissionLifecycleCmd { active: false, ..Default::default() };
        assert!(!b.retry(Some(end), None, t + seconds(21)).unwrap().active);
    }

    #[test]
    fn a_host_cannot_keep_the_screen_black() {
        let start = Instant::now();
        let fade = |fade_in| ScreenFadeCmd { fade_in, duration_ms: 500, hold_faded: !fade_in };
        let mut b = Bounds::NEW;
        let mut step = |what: Vec<ScreenFadeCmd>, mission, after| {
            let mut fades = what;
            b.fade(&mut fades, mission, start + after);
            fades.iter().map(|f| f.fade_in).collect::<Vec<bool>>()
        };
        assert_eq!(step(vec![fade(false)], false, seconds(0)), [false; 0], "no mission");
        assert_eq!(step(vec![fade(false); 9], true, seconds(1)), [false], "one of them");
        assert_eq!(step(vec![fade(true), fade(true)], true, seconds(2)), [true]);
        assert_eq!(step(vec![fade(false)], true, seconds(3)), [false; 0], "no flicker");
        assert_eq!(step(vec![fade(false)], true, seconds(5)), [false]);
        assert_eq!(step(vec![], true, seconds(14)), [false; 0]);
        assert_eq!(step(vec![], true, seconds(15)), [true], "given back by itself");
        assert_eq!(step(vec![fade(false)], true, seconds(30)), [false; 0], "and not taken for a while");
        assert_eq!(step(vec![fade(false)], true, seconds(36)), [false]);
    }

    #[test]
    fn the_hosts_words_keep_the_titles_short_tokens_and_no_tag() {
        let is = |text: &str, want: &str| assert_eq!(plain(text), want, "{text}");
        is("Go to the ~y~port~s~.", "Go to the ~y~port~s~.");
        is("Press ~INPUT_ENTER~", "Press ~INPUT_ENTER~");
        is("a <img src='x'>b</img> c", "a b c");
        is("1 < 2", "1 ");
        is("~a b~ é ~", "a b é ");
        is("", "");
        assert_eq!(plain(&format!("~{}~x", "a".repeat(200))), format!("{}x", "a".repeat(200)));
    }
}
