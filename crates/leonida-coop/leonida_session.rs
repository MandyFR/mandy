// What a session is for (free roam or the story), its rules and its race, as Leonida's tab asks
// for them: included into `coop.rs` so it can reach the session. Written for Leonida; nothing of
// it changes a byte of the protocol.
//
// The story is asked for twice. The host's `StoryModeConfig` opens nothing by itself: a guest
// waits at the door (`guard::Mode::Door`) until this player said yes ([`leonida_story_yes`]), and
// only then takes what a story session brings. A host that says nothing of a story, any older one
// among them, is free roam as before.

use crate::guard;

/// What a host asks for, before the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostRules {
    /// The story, for this many players (2 or 4); free roam without.
    pub story: Option<u8>,
    /// The most players, the host included.
    pub players: u8,
    /// Whether the players may shoot each other.
    pub shoot: bool,
    /// Whether the stars of one are everybody's.
    pub stars: bool,
    /// Whether the host's passers-by and traffic are.
    pub streets: bool,
    /// Whether the host's time and weather are; in a story they always are.
    pub world: bool,
}

/// The host's story, as far as a guest was told: for how many, and who has the partner's place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Told {
    players: u8,
    partner: u32,
}

/// A session as its two sides agreed on it.
struct Agreed {
    /// This player's game may play the story with others ([`leonida_begin`]).
    open: bool,
    told: Option<Told>,
    yes: bool,
    /// When a guest first saw its host in the world.
    met_ms: u64,
    /// When the host last said that it is the story.
    said_ms: u64,
    /// When the host last said who is it ([`TAG_SAID_EVERY_MS`]).
    tag_said_ms: u64,
    /// The race whose start was said again, and when its stop is to be.
    race_again: u32,
    stop_again_ms: u64,
    /// How long this guest has waited for the host's first word.
    waits: HostWait,
}

/// A guest who is in a room, or knocks at a host's, and does not hear the host: not yet, or no more. The relay's word says
/// that there is a room, not that its host is still there, and a direct session has nobody to say it. Only the time of
/// this PC's own updates counts.
#[derive(Clone, Copy, Default)]
struct HostWait {
    at_ms: u64,
    waited_ms: u64,
    told: bool,
}

/// A host whose game loads may take this long and more: the guest is told so.
const HOST_IS_SLOW_MS: u64 = 20_000;
/// Nobody loads for longer than this.
const HOST_IS_GONE_MS: u64 = 90_000;
/// The guest is to be told that it may take a minute.
static HOST_IS_SLOW: AtomicBool = AtomicBool::new(false);

impl HostWait {
    /// Whether the host was waited for in vain.
    fn look(&mut self, heard: bool, now_ms: u64) -> bool {
        if heard {
            // (They leave the players there twenty seconds after their last word.)
            *self = Self::default();
            return false;
        }
        let since = if self.at_ms == 0 { 0 } else { now_ms.saturating_sub(self.at_ms) };
        self.waited_ms += since.min(RELAY_STEP_MS);
        self.at_ms = now_ms.max(1);
        if self.waited_ms >= HOST_IS_SLOW_MS && !std::mem::replace(&mut self.told, true) {
            HOST_IS_SLOW.store(true, Ordering::Release);
        }
        self.waited_ms >= HOST_IS_GONE_MS
    }
}

/// Whether to tell this guest that a host who loads may take a minute: once each time they are waited for.
pub fn leonida_host_is_slow() -> bool {
    HOST_IS_SLOW.swap(false, Ordering::AcqRel) && is_active()
}

/// The end of a session whose host this guest does not hear, who is not left to wait for ever.
fn host_never_came(rt: &mut CoopRuntime, now_ms: u64) -> Option<Why> {
    if rt.mode != COOP_MODE_CLIENT || !guard::on() {
        return None;
    }
    let host = rt.host_peer_id;
    let heard = rt.peers.iter().any(|p| (host == 0 || p.peer_id == host) && p.has_valid_pose);
    let gone = agreed().waits.look(heard, now_ms);
    gone.then(|| {
        leave_room_locked(rt);
        Why::Silent
    })
}

static AGREED: Mutex<Agreed> = Mutex::new(Agreed::NEW);

impl Agreed {
    const NEW: Agreed = Agreed {
        open: false,
        told: None,
        yes: false,
        met_ms: 0,
        said_ms: 0,
        tag_said_ms: 0,
        race_again: 0,
        stop_again_ms: 0,
        waits: HostWait { at_ms: 0, waited_ms: 0, told: false },
    };
}

fn agreed() -> std::sync::MutexGuard<'static, Agreed> {
    AGREED.lock().unwrap_or_else(|e| e.into_inner())
}

/// How often a story's host says that it is one: a packet may be lost, and a guest at the door
/// waits [`DOOR_MS`] for it.
const STORY_SAID_EVERY_MS: u64 = 1_000;
const DOOR_MS: u64 = 2_500;
/// A race's start and its stop are said once more after this long, for a guest who missed them.
const RACE_AGAIN_MS: u64 = 500;

/// Before a session: what it is to be, for its host (`Some`) or a guest. `story_open`: whether
/// this game plays the story with others at all; without it a guest of a story session plays in
/// free roam beside it, as before there were modes.
pub fn leonida_begin(host: Option<HostRules>, story_open: bool) {
    // (The title's update has not seen to the end of the session before: it does at the next one, whatever becomes of this.)
    if WAS_ON.swap(false, Ordering::AcqRel) {
        OWED_BLACK.store(guard::story() && guard::left_black(), Ordering::Release);
        END_OWED.store(true, Ordering::Release);
    }
    leonida_over();
    *agreed() = Agreed { open: story_open, ..Agreed::NEW };
    let Some(rules) = host else {
        guard::enter(if story_open { guard::Mode::Door } else { guard::Mode::Free });
        return;
    };
    let story = rules.story.filter(|_| story_open).map(|n| n.clamp(2, 4));
    // What this host's state says of its missions: only a story shares them.
    set_story_sync(story.is_some());
    COOP_STORY_COOP_ACTIVE_MODE.store(story.is_some(), Ordering::Release);
    COOP_STORY_COOP_MAX_PLAYERS.store(story.unwrap_or(2), Ordering::Release);
    set_lobby_max_players(story.unwrap_or(rules.players));
    set_friendly_fire(rules.shoot);
    set_shared_wanted(rules.stars);
    leonida_host_shares_streets(rules.streets);
    set_sync_world(rules.world || story.is_some());
    guard::enter(if story.is_some() { guard::Mode::StoryHost } else { guard::Mode::Free });
}

/// The last update could not read the session.
static NOT_READ: AtomicBool = AtomicBool::new(false);

/// What an update has that could not read the session: nothing. What it had `taken` out of the lists is there again for the
/// next one.
fn leonida_not_read(taken: CoopTickActions) -> CoopTickActions {
    NOT_READ.store(true, Ordering::Release);
    if !taken.despawn_entities.is_empty() {
        queue_pending_despawns(taken.despawn_entities);
    }
    taken.toasts.into_iter().for_each(|(title, body)| push_async_toast(title, body));
    COOP_FORCE_WORLD_SYNC_CLEAR.fetch_or(taken.world_sync_clear, Ordering::AcqRel);
    CoopTickActions::default()
}

/// Whether the update just now could not; told once.
pub(crate) fn leonida_was_not_read() -> bool {
    NOT_READ.swap(false, Ordering::AcqRel)
}

/// For the tests of `hook.rs`, in a process of their own: what the next update has, `None` for one that cannot read the session.
#[cfg(test)]
static LEONIDA_TEST_GIVES: Mutex<Option<Option<CoopTickActions>>> = Mutex::new(None);

#[cfg(test)]
pub(crate) fn leonida_test_gives(what: Option<CoopTickActions>) {
    *LEONIDA_TEST_GIVES.lock().unwrap_or_else(|e| e.into_inner()) = Some(what);
}

/// After a session, and before one: nothing of its mode and rules is left.
pub fn leonida_over() {
    guard::enter(guard::Mode::Free);
    guard::forget();
    crate::gifts::forget();
    *agreed() = Agreed::NEW;
    HOST_IS_SLOW.store(false, Ordering::Release);
    COOP_STORY_COOP_ACTIVE_MODE.store(false, Ordering::Release);
    COOP_STORY_MISSION_ACTIVE.store(false, Ordering::Release);
    LEONIDA_HOST_TRAFFIC_MS.store(0, Ordering::Release);
    LEONIDA_HOST_SAYS_NOBODY.store(false, Ordering::Release);
    crate::meter::forget();
    forget_named();
    forget_blows();
    forget_holds();
    forget_pins();
    forget_car_looks();
    forget_clothes();
    forget_busy();
    crate::hook::leonida_forget_occupations();
    crate::hook::leonida_forget_looks();
    forget_heard();
    forget_able();
    forget_stories();
    forget_riders();
    crate::hook::leonida_forget_shocks();
    crate::hook::leonida_forget_who_went();
    crate::hook::leonida_forget_feet();
    crate::hook::leonida_forget_harm();
    crate::hook::leonida_forget_faces();
    crate::hook::leonida_forget_fights();
    COOP_PASSIVE_MODE.store(false, Ordering::Release);
    COOP_FRIENDLY_FIRE.store(false, Ordering::Release);
    COOP_SHARED_WANTED.store(false, Ordering::Release);
    leonida_host_shares_streets(true);
    COOP_SYNC_WORLD.store(true, Ordering::Release);
    set_story_sync(true);
}

/// The engine failed while it held some of these: they are taken as they are ([`crate::hook::leonida_clean_up`]).
pub(crate) fn leonida_unpoison() {
    COOP_RUNTIME.clear_poison();
    PENDING_DESPAWN_ENTITIES.clear_poison();
}

#[cfg(test)]
pub(crate) fn leonida_fails_with_the_session_for_tests() {
    let _held = COOP_RUNTIME.lock();
    panic!("(a test's)");
}

/// A session was on at the last update.
static WAS_ON: AtomicBool = AtomicBool::new(false);

/// Whether a session just ended: told once, and not once another one was begun ([`leonida_begin`]).
pub(crate) fn leonida_just_ended() -> bool {
    !is_active() && WAS_ON.swap(false, Ordering::AcqRel)
}

/// A session ended and another was begun before the title's update could see to that; and whether the story of the one before
/// had left this player's screen black.
static END_OWED: AtomicBool = AtomicBool::new(false);
static OWED_BLACK: AtomicBool = AtomicBool::new(false);

/// That, once, for the update that sees to it before anything else.
pub(crate) fn leonida_end_owed() -> Option<bool> {
    END_OWED.swap(false, Ordering::AcqRel).then(|| OWED_BLACK.swap(false, Ordering::AcqRel))
}

/// Whether the player is still to be given back what a session changed that is over, by the title's next update.
pub fn leonida_end_waits() -> bool {
    END_OWED.load(Ordering::Acquire) || !is_active() && WAS_ON.load(Ordering::Acquire)
}

/// The story of the session on, for how many: what this player plays, or what the host plays.
pub fn leonida_story() -> Option<u8> {
    match guard::mode() {
        guard::Mode::StoryHost | guard::Mode::StoryGuest => Some(story_coop_max_players()),
        guard::Mode::Free | guard::Mode::Door => None,
    }
}

/// The host's story this player was not asked into, or has not said yes to.
pub fn leonida_story_offered() -> Option<u8> {
    let a = agreed();
    a.told.filter(|_| guard::mode() != guard::Mode::StoryGuest).map(|t| t.players)
}

/// Whether a guest waits: for the host's mode, or for this player's yes.
pub fn leonida_at_the_door() -> bool {
    is_active() && guard::mode() == guard::Mode::Door
}

/// This player says yes to the host's story. False when there is none to say yes to.
pub fn leonida_story_yes() -> bool {
    let mut a = agreed();
    a.yes = a.open && a.told.is_some();
    a.yes
}

/// The host's word on the story, kept for [`leonida_session_step`]. True when the engine may take
/// it as it stands: only its own tests, which run without Leonida's limits.
fn leonida_story_told(story: bool, players: u8, partner: u32) -> bool {
    if !guard::on() {
        return true;
    }
    let mut a = agreed();
    a.told = story.then(|| Told { players: players.clamp(2, 4), partner });
    a.yes &= story;
    false
}

/// What a guest's mode becomes. `met`: for how long the host has been seen; `story`: whether its
/// own state says that missions are shared (a Menyoo host's does in free roam too).
fn guest_mode(now: guard::Mode, a: &Agreed, met: Option<u64>, story: bool) -> guard::Mode {
    use guard::Mode::{Door, Free, StoryGuest};
    match (now, a.told) {
        (_, Some(_)) if a.yes && story => StoryGuest,
        (StoryGuest, _) => Free,
        (Door, told) if met.is_some_and(|ms| !story || (told.is_none() && ms >= DOOR_MS)) => Free,
        (as_is, _) => as_is,
    }
}

/// The session's share of an update, before the engine's. True when the host's story just ended
/// for this guest while the session goes on: its marks are to be taken away.
pub(crate) fn leonida_session_step() -> bool {
    if !is_active() || !guard::on() {
        return false;
    }
    WAS_ON.store(true, Ordering::Release);
    let Ok(mut rt) = COOP_RUNTIME.try_lock() else {
        return false;
    };
    let now_ms = coop_now_ms();
    match rt.mode {
        COOP_MODE_HOST => {
            host_says_again(&mut rt, now_ms);
            false
        }
        COOP_MODE_CLIENT => guest_step(&mut rt, now_ms),
        _ => false,
    }
}

/// How often the host says who is it in a game of tag: a pass goes for three seconds (`leonida_sure`), and one who was
/// cut off for longer kept the old one to the round's end.
const TAG_SAID_EVERY_MS: u64 = 2_000;

/// The round as the host has it, to every guest, in the words every build reads. Not at its end ([`HIT_LIVES_MS`],
/// `leonida_sure`): a copy sent again that came after a guest ended the round would begin it again there.
fn send_tag(rt: &mut CoopRuntime, round_rem_ms: u64) {
    rt.party_seq = rt.party_seq.wrapping_add(1);
    let msg = PartySyncMsg::TagState {
        active: true,
        it_peer_id: rt.tag.it_peer_id,
        round_rem_ms: round_rem_ms.min(u64::from(u32::MAX)) as u32,
        transfers: rt.tag.transfers,
        mode_flags: rt.tag.mode_flags,
    };
    let pkt = PartySyncPacket { peer_id: rt.local_peer_id, seq: rt.party_seq, flags: 0, msg };
    let _ = send_raw_to_all_locked(rt, &pkt.encode());
}

fn host_says_again(rt: &mut CoopRuntime, now_ms: u64) {
    let mut a = agreed();
    let tag_left = rt.tag.round_end_ms.saturating_sub(now_ms);
    if rt.tag.active
        && tag_left > u64::from(HIT_LIVES_MS)
        && !rt.peers.is_empty()
        && now_ms.saturating_sub(a.tag_said_ms) >= TAG_SAID_EVERY_MS
    {
        a.tag_said_ms = now_ms;
        send_tag(rt, tag_left);
    }
    if guard::mode() == guard::Mode::StoryHost
        && !rt.peers.is_empty()
        && now_ms.saturating_sub(a.said_ms) >= STORY_SAID_EVERY_MS
    {
        a.said_ms = now_ms;
        let _ = send_story_mode_config_locked(rt);
    }
    let left = rt.race.countdown_end_ms.saturating_sub(now_ms);
    if rt.race.phase == RACE_PHASE_COUNTDOWN {
        a.stop_again_ms = 0;
        if a.race_again != rt.race.race_id && left > 0 && left <= 3_000 - RACE_AGAIN_MS {
            a.race_again = rt.race.race_id;
            send_race(rt, left as u16);
        }
    } else if a.stop_again_ms != 0 && now_ms >= a.stop_again_ms {
        a.stop_again_ms = 0;
        if rt.race.phase == RACE_PHASE_IDLE {
            send_race(rt, 0);
        }
    }
}

/// The race as it is, to every guest.
fn send_race(rt: &mut CoopRuntime, countdown_ms: u16) {
    rt.party_seq = rt.party_seq.wrapping_add(1);
    let msg = PartySyncMsg::RaceControl {
        phase: rt.race.phase,
        start_pos: rt.race.start_pos,
        finish_pos: rt.race.finish_pos,
        countdown_ms,
        race_id: rt.race.race_id,
    };
    let pkt = PartySyncPacket { peer_id: rt.local_peer_id, seq: rt.party_seq, flags: 0, msg };
    let _ = send_raw_to_all_locked(rt, &pkt.encode());
}

fn guest_step(rt: &mut CoopRuntime, now_ms: u64) -> bool {
    let mut a = agreed();
    let host = rt.host_peer_id;
    if a.met_ms == 0 && host != 0 && rt.peers.iter().any(|p| p.peer_id == host && p.has_valid_pose) {
        a.met_ms = now_ms.max(1);
    }
    let met = (a.met_ms != 0).then(|| now_ms.saturating_sub(a.met_ms));
    let was = guard::mode();
    let story = COOP_HOST_STORY_SYNC.load(Ordering::Acquire);
    let is = guest_mode(was, &a, met, story);
    if is == guard::Mode::StoryGuest
        && let Some(told) = a.told
        && (was != is || rt.designated_story_partner_peer_id != told.partner)
    {
        rt.story_coop_mode = true;
        rt.story_coop_max_players = told.players;
        rt.designated_story_partner_peer_id = told.partner;
        rt.story.enabled = true;
        COOP_STORY_COOP_MAX_PLAYERS.store(told.players, Ordering::Release);
        COOP_DESIGNATED_PARTNER_PEER_ID.store(told.partner, Ordering::Release);
        COOP_STORY_COOP_ACTIVE_MODE.store(true, Ordering::Release);
    }
    if was == is {
        return false;
    }
    guard::enter(is);
    let ended = was == guard::Mode::StoryGuest;
    if ended {
        a.yes = false;
        rt.story_coop_mode = false;
        rt.story.active = false;
        COOP_STORY_COOP_ACTIVE_MODE.store(false, Ordering::Release);
        COOP_STORY_MISSION_ACTIVE.store(false, Ordering::Release);
    }
    if was == guard::Mode::Door {
        // What came once while this player was at the door comes again: the place beside the host,
        // its time, weather and traffic.
        rt.pending_auto_tp_to_host = COOP_AUTO_TP_HOST.load(Ordering::Relaxed);
        rt.last_world_sync_hour_min = (255, 255);
        rt.last_world_sync_weather = -999;
        rt.client_last_ws_digest = 0;
    }
    ended
}

/// Stops the race of the session, for everybody.
pub fn leonida_stop_race() -> bool {
    let stopped = stop_street_race();
    if stopped {
        agreed().stop_again_ms = coop_now_ms() + RACE_AGAIN_MS;
    }
    stopped
}

/// Whether a race is on (its countdown counts).
pub fn leonida_racing() -> bool {
    hud_view().is_some_and(|v| v.race.as_ref().is_some_and(|r| r.phase != HudRacePhase::Over))
}

/// How long the relay of a room may say nothing: it is asked every two seconds and answers at once.
const RELAY_SILENT_MS: u64 = 15_000;
/// The most one update of the game counts for: what came while the title loads waits in the socket.
const RELAY_STEP_MS: u64 = 500;

/// How long a room's relay has said nothing, by the updates of the game that looked.
struct RelayWatch {
    /// The session looked at, and when.
    session: u64,
    at_ms: u64,
    silent_ms: u64,
}

impl RelayWatch {
    const NEW: RelayWatch = RelayWatch { session: 0, at_ms: 0, silent_ms: 0 };

    /// A look at an update: whether the room's relay is gone. `room`: there is one.
    fn look(&mut self, session: u64, room: bool, heard: bool, now_ms: u64) -> bool {
        if self.session != session || !room || heard {
            *self = RelayWatch { session, at_ms: now_ms, silent_ms: 0 };
            return false;
        }
        self.silent_ms += now_ms.saturating_sub(self.at_ms).min(RELAY_STEP_MS);
        self.at_ms = now_ms;
        self.silent_ms >= RELAY_SILENT_MS
    }
}

static RELAY_WATCH: Mutex<RelayWatch> = Mutex::new(RelayWatch::NEW);
static RELAY_GONE: AtomicBool = AtomicBool::new(false);

/// Told at each update of a session, once what came was read.
fn look_at_the_relay(rt: &CoopRuntime, heard: bool, now_ms: u64) {
    let room = rt.relay_addr.is_some() && !rt.room_code.is_zero();
    let mut watch = RELAY_WATCH.lock().unwrap_or_else(|e| e.into_inner());
    let gone = watch.look(current_session_gen(), room, heard, now_ms);
    if RELAY_GONE.swap(gone, Ordering::AcqRel) != gone {
        tracing::info!("online: the room's relay {}", if gone { "says nothing any more" } else { "answers again" });
    }
}

/// Whether the relay of the room says nothing any more: nobody can join by its code, and those who speak through it are
/// not heard. Those connected straight stay. Lock-free.
pub(crate) fn leonida_players_there() -> usize {
    COOP_PEER_COUNT.load(Ordering::Relaxed)
}

pub fn leonida_relay_gone() -> bool {
    is_active() && RELAY_GONE.load(Ordering::Acquire)
}

#[cfg(test)]
mod leonida_session_tests {
    use super::*;
    use crate::guard::Mode::{Door, Free, StoryGuest};

    fn told(yes: bool) -> Agreed {
        Agreed { open: true, told: Some(Told { players: 2, partner: 9 }), yes, ..Agreed::NEW }
    }

    #[test]
    fn a_guest_waits_at_the_door_until_the_mode_is_known_and_the_story_is_agreed_to() {
        let silent = Agreed { open: true, ..Agreed::NEW };
        assert_eq!(guest_mode(Door, &silent, None, false), Door, "the host is not seen yet");
        assert_eq!(guest_mode(Door, &silent, Some(0), false), Free, "it shares no missions");
        assert_eq!(guest_mode(Door, &silent, Some(100), true), Door, "it may still say so");
        assert_eq!(guest_mode(Door, &silent, Some(DOOR_MS), true), Free);
        // Told and not agreed to: at the door for as long as it takes, whatever the host sends.
        assert_eq!(guest_mode(Door, &told(false), Some(600_000), true), Door);
        assert_eq!(guest_mode(Door, &told(true), Some(600_000), true), StoryGuest);
        assert_eq!(guest_mode(Door, &told(false), Some(9), false), Free, "it shares none after all");
        // Told in the middle of a session: free roam goes on until agreed to.
        assert_eq!(guest_mode(Free, &told(false), Some(9), true), Free);
        assert_eq!(guest_mode(Free, &told(true), Some(9), true), StoryGuest);
        // The host is done with it.
        assert_eq!(guest_mode(StoryGuest, &told(true), Some(9), false), Free);
        assert_eq!(guest_mode(StoryGuest, &silent, Some(9), true), Free);
        assert_eq!(guest_mode(StoryGuest, &told(true), Some(9), true), StoryGuest);
    }

    /// What was asked to be taken away, and what was to be said, is there again for the update after.
    #[test]
    fn an_update_that_cannot_read_the_session_loses_nothing() {
        let _guard = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = leave_lobby();
        let host = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("a socket");
        join_lobby(&host.local_addr().unwrap().to_string(), "Me").expect("join");
        let _ = (drain_pending_despawns(), drain_async_toasts(), leonida_was_not_read());
        COOP_FORCE_WORLD_SYNC_CLEAR.store(true, Ordering::Release);
        queue_pending_despawns(vec![0x5_0000]);
        push_async_toast("Said".to_owned(), "once".to_owned());
        let local = LocalCoopFrame { pos: [100.0, 200.0, 10.0], ..LocalCoopFrame::default() };
        let another = COOP_RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
        for _ in 0..2 {
            let a = tick_network_and_peers(&local);
            assert!(a.despawn_entities.is_empty() && a.toasts.is_empty() && !a.world_sync_clear);
            assert!(leonida_was_not_read() && !leonida_was_not_read(), "told once");
        }
        drop(another);
        let a = tick_network_and_peers(&local);
        assert!(!leonida_was_not_read() && a.world_sync_clear);
        assert_eq!((a.despawn_entities, a.toasts.len()), (vec![0x5_0000], 1));
        let _ = leave_lobby();
    }

    /// Windows' firewall told no (« Cancel » in its window) lets in what answers this PC's own packets and nothing
    /// else. A session by code asks the relay first, so all it needs comes that way: here the two never hear each
    /// other but through the relay. Nor does it listen where a direct session or this PC's own relay would: those
    /// ports are taken.
    #[test]
    fn a_session_by_code_needs_nothing_to_come_in_unasked() {
        let _guard = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = leave_lobby();
        stop_embedded_relay();
        let server = own_relay(0).expect("a relay");
        let relay = SocketAddr::from((Ipv4Addr::LOCALHOST, server.local_addr().port()));
        let ports = [DEFAULT_COOP_PORT, DEFAULT_CONFIG_RELAY_PORT];
        let _taken = ports.map(|port| UdpSocket::bind((Ipv4Addr::LOCALHOST, port)));
        let code = create_room(&relay.to_string(), "Host").expect("a session by code");
        let room_code = RoomCode::parse(&code).expect("a code");
        assert_eq!(embedded_relay_port(), None, "no relay of its own");
        let at = COOP_RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).bind_port;
        assert!(at != 0 && !ports.contains(&at), "{at}");

        const GUEST: u32 = 0x4755_4553;
        let guest = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("a socket");
        guest.set_nonblocking(true).unwrap();
        let join = RelayMessage::JoinRoom {
            room_code,
            peer_id: GUEST,
            name: "Guest".into(),
            platform: PlatformTag::PcWindows,
            local_lan_port: guest.local_addr().unwrap().port(),
        };
        guest.send_to(&join.encode(), relay).unwrap();
        let local = LocalCoopFrame { pos: [100.0, 200.0, 10.0], ..LocalCoopFrame::default() };
        let (mut heard, mut seen) = (false, false);
        for seq in 1..=300u32 {
            let state = CoopPacket {
                kind: PKT_STATE,
                peer_id: GUEST,
                name: "Guest".into(),
                pos: [100.0, 205.0, 10.0],
                health_pct: 100,
                seq: seq as _,
                ..CoopPacket::default()
            };
            let (sender_peer_id, target_peer_id, payload) = (GUEST, 0, state.encode().to_vec());
            let said = RelayMessage::RelayForward { room_code, sender_peer_id, target_peer_id, payload };
            guest.send_to(&said.encode(), relay).unwrap();
            let _ = tick_network_and_peers(&local);
            let mut buf = [0u8; MAX_UDP_PAYLOAD + 64];
            while let Ok((n, from)) = guest.recv_from(&mut buf) {
                // What the host tries straight to the guest does not arrive either.
                if from == relay
                    && let Some(RelayMessage::RelayForward { payload, .. }) = RelayMessage::decode(&buf[..n])
                    && let Some(MycpPacket::State(p)) = MycpPacket::decode(&payload)
                {
                    heard |= p.kind == PKT_STATE && p.peer_id == local_peer_id() && p.pos == local.pos;
                }
            }
            seen |= hud_view().is_some_and(|v| v.players.iter().any(|p| p.name == "Guest"));
            if heard && seen {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(seen, "the host does not see the guest");
        assert!(heard, "the guest does not hear the host");
        let paths = transport_summary();
        assert_eq!((paths.direct_peers, paths.relayed_peers), (0, 1));
        let _ = leave_lobby();
        let _ = drain_pending_despawns();
        server.stop();
    }

    /// A host who keeps their streets to themselves: in the story too. What the missions need goes by itself
    /// (`mission_only_mode`), and a guest's own streets stay as long as only that comes.
    #[test]
    fn the_hosts_streets_stay_theirs_in_a_story_too() {
        let _guard = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for story in [guard::Mode::Free, guard::Mode::StoryHost, guard::Mode::StoryGuest] {
            guard::enter(story);
            leonida_share_traffic(false);
            assert!(!proximity_traffic_sync_enabled(), "{story:?}");
            leonida_share_traffic(true);
            assert!(proximity_traffic_sync_enabled(), "{story:?}");
        }
        guard::enter(guard::Mode::Free);
        LEONIDA_HOST_TRAFFIC_MS.store(0, Ordering::SeqCst);
        assert!(!leonida_host_traffic_comes(), "nothing but a mission's came");
        LEONIDA_HOST_TRAFFIC_MS.store(coop_now_ms().max(1), Ordering::SeqCst);
        assert!(leonida_host_traffic_comes());
        LEONIDA_HOST_TRAFFIC_MS.store(0, Ordering::SeqCst);
    }

    /// What the host chose for everybody holds in their session alone; in a story the time and the weather are the host's.
    #[test]
    fn a_hosts_word_on_stars_streets_and_weather_goes_with_the_session() {
        let _guard = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = leave_lobby();
        let now = || (shared_wanted_enabled(), leonida_host_streets(), effective_sync_world());
        let rules = HostRules { story: None, players: 8, shoot: false, stars: true, streets: false, world: false };
        leonida_begin(Some(rules), true);
        assert_eq!(now(), (true, false, false));
        assert!(proximity_traffic_sync_enabled(), "no host yet: a guest has what their host sends");
        let _ = host_lobby_ephemeral("Host").expect("host");
        assert!(!proximity_traffic_sync_enabled());
        leonida_host_shares_streets(true);
        assert!(proximity_traffic_sync_enabled() && !effective_sync_world(), "one without the other");
        let _ = leave_lobby();
        leonida_begin(Some(HostRules { story: Some(2), ..rules }), true);
        assert!(effective_sync_world());
        leonida_over();
        assert_eq!(now(), (false, true, true));
        // (For the next test: a story's two players are no limit of theirs.)
        set_lobby_max_players(8);
    }

    /// Over this PC's own loopback: of a host in a mission who keeps their streets, only the mission's cars go out.
    #[test]
    fn a_mission_brings_its_own_cars_and_no_others() {
        let _guard = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = leave_lobby();
        host_lobby_inner(0, "MissionHost").expect("a session");
        let host = SocketAddr::from(([127, 0, 0, 1], status().remote_port));
        let guest = UdpSocket::bind("127.0.0.1:0").expect("a socket");
        guest.set_nonblocking(true).unwrap();
        let state = CoopPacket {
            kind: PKT_STATE,
            peer_id: 0x7788_99AA,
            name: "Guest".into(),
            platform: PlatformTag::PcWindows,
            ped_model: 0x0D71_14C9,
            pos: [525.0, 300.0, 20.0],
            health_pct: 100,
            seq: 1,
            ..CoopPacket::default()
        };
        guest.send_to(&state.encode(), host).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let me = LocalCoopFrame { pos: [500.0, 300.0, 20.0], health_pct: 100, ..LocalCoopFrame::default() };
        let _ = tick_network_and_peers(&me);
        assert_eq!(status().peer_count, 1);
        let car = |net_id: u32, flags: u8| WorldSyncEntity {
            net_id,
            is_veh: true,
            model_hash: 0xCAFE,
            pos: [540.0 + net_id as f32 * 10.0, 330.0, 20.0],
            heading_deg: 0.0,
            vel: [0.0; 3],
            flags,
        };
        guard::enter(guard::Mode::StoryHost);
        for (shares, goes) in [(false, vec![2]), (true, vec![1, 2])] {
            leonida_share_traffic(shares);
            {
                let mut rt = COOP_RUNTIME.lock().unwrap();
                rt.story.active = true;
                rt.last_world_sync_tx = None;
                rt.ws_delta.reset();
            }
            assert!(submit_host_world_sync_inner(me.pos, &[car(1, 0), car(2, WORLD_ENT_FLAG_MISSION)], &[], &[], &[]));
            std::thread::sleep(Duration::from_millis(25));
            let (mut got, mut buf) = (Vec::new(), [0u8; MAX_UDP_PAYLOAD + 64]);
            while let Ok((n, _)) = guest.recv_from(&mut buf) {
                if let Some(MycpPacket::WorldSync(ws)) = MycpPacket::decode(&buf[..n]) {
                    got.extend(ws.entities.iter().map(|e| e.net_id));
                }
            }
            got.sort_unstable();
            assert_eq!(got, goes, "shared: {shares}");
        }
        guard::enter(guard::Mode::Free);
        let _ = leave_lobby();
    }

    #[test]
    fn a_relay_is_gone_after_fifteen_seconds_of_the_game_without_a_word() {
        let (mut w, mut none) = (RelayWatch::NEW, RelayWatch::NEW);
        let mut at = 1_000;
        assert!(!w.look(1, true, true, at));
        // One word a second is enough; nor does a session without a room have one to lose.
        for i in 0..1_000 {
            at += 33;
            assert!(!w.look(1, true, i % 30 == 0, at) && !none.look(1, false, false, at));
        }
        assert!(!w.look(1, true, true, at));
        // The title loads for a minute: what the relay said meanwhile was not read yet.
        at += 60_000;
        assert!(!w.look(1, true, false, at));
        let from = at;
        while at - from < 60_000 && !w.look(1, true, false, at) {
            at += 33;
        }
        assert!((14_000..15_100).contains(&(at - from)), "{}", at - from);
        assert!(w.look(1, true, false, at + 33));
        assert!(!w.look(1, true, true, at + 66), "it is back");
        for _ in 0..1_000 {
            at += 33;
            w.look(1, true, false, at);
        }
        assert!(!w.look(2, true, false, at), "another session begins anew");
    }

    #[test]
    fn a_host_who_never_comes_is_not_waited_for_for_ever() {
        let mut waits = HostWait::default();
        let mut now = 5_000;
        let mut updates = |waits: &mut HostWait, ms: u64, heard: bool| {
            (0..ms / 40).any(|_| {
                now += 40;
                waits.look(heard, now)
            })
        };
        assert!(!updates(&mut waits, 19_000, false) && !waits.told);
        assert!(!updates(&mut waits, 2_000, false) && waits.told, "told that it may take a minute");
        assert!(!updates(&mut waits, 68_000, false));
        assert!(updates(&mut waits, 2_000, false));
        // This PC's own game loads for five minutes: half a second of that counts.
        let mut waits = HostWait::default();
        assert!(!waits.look(false, 1_000) && !waits.look(false, 301_000));
        assert_eq!(waits.waited_ms, RELAY_STEP_MS);
        // Heard, and gone later: from then on, and as long.
        assert!(!waits.look(true, 301_040) && waits.waited_ms == 0);
        let gone = (0..10_000).find(|i| waits.look(false, 301_080 + 40 * i));
        assert_eq!(gone, Some(HOST_IS_GONE_MS / 40));
        HOST_IS_SLOW.store(false, Ordering::Release);
    }

    /// What a guest goes through whose host speaks for `talks_ms` and then no more, with a clock set by hand: when they are
    /// told that it may take a minute, and when the session ended, in seconds.
    fn waits_for_a_host(at: SocketAddr, talks_ms: u64) -> (Option<u64>, Option<u64>) {
        use crate::clock::by_hand;
        by_hand::set(1_000);
        by_hand::carry();
        leonida_begin(None, false);
        join_lobby(&at.to_string(), "Guest").expect("join");
        COOP_RUNTIME.lock().unwrap().receiver = Some(crate::receive::Receiver::by_hand());
        let local = LocalCoopFrame { pos: [100.0, 200.0, 10.0], ..LocalCoopFrame::default() };
        let (mut told, mut ended) = (None, None);
        for ms in (0..200_000u64).step_by(40) {
            by_hand::set(1_000 + ms);
            if ms < talks_ms {
                let state = CoopPacket {
                    kind: PKT_STATE,
                    flags: FLAG_IS_HOST,
                    peer_id: 0x5349_4C01,
                    name: "Host".into(),
                    pos: [100.0, 205.0, 10.0],
                    health_pct: 100,
                    seq: (ms / 40 + 1) as u16,
                    tx_stamp_ms: ms as u32,
                    ..CoopPacket::default()
                };
                let rt = COOP_RUNTIME.lock().unwrap();
                rt.receiver.as_ref().unwrap().give(at, coop_now_ms(), &state.encode());
            }
            let _ = leonida_session_step();
            let _ = tick_network_and_peers(&local);
            by_hand::take();
            if leonida_host_is_slow() {
                assert_eq!(told.replace(ms / 1_000), None, "told once");
            }
            if !is_active() {
                ended = Some(ms / 1_000);
                break;
            }
        }
        (told, ended)
    }

    /// In a process of its own ([`a_host_who_says_nothing_is_not_waited_for`]).
    #[test]
    #[ignore = "run by the test below, alone in its process"]
    fn alone_a_guest_of_a_host_who_says_nothing() {
        crate::guard::set(true);
        DOORS.store(true, Ordering::Relaxed);
        // An address where nobody listens, with an invitation and without.
        let nobody = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap();
        for carried in [leonida_invite::Secret::parse("4HTQ-XB7P"), None] {
            let door = carried.is_some();
            leonida_carry(carried);
            assert_eq!(waits_for_a_host(nobody, 0), (Some(20), Some(90)), "door: {door}");
            assert_eq!(leonida_refused(), Some(Why::Silent));
        }
        // One who was there for a minute, and stops without a goodbye: gone from the players twenty seconds later.
        leonida_carry(None);
        let (told, ended) = waits_for_a_host(nobody, 60_000);
        assert!(told.is_some_and(|s| (98..=102).contains(&s)), "{told:?}");
        assert!(ended.is_some_and(|s| (168..=172).contains(&s)), "{ended:?}");
        assert_eq!(leonida_refused(), Some(Why::Silent));
    }

    #[test]
    fn a_host_who_says_nothing_is_not_waited_for() {
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--ignored"])
            .arg("coop::leonida_session_tests::alone_a_guest_of_a_host_who_says_nothing")
            .output()
            .expect("run");
        let said = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success() && said.contains("1 passed"), "{said}");
    }

    /// Over this PC's own loopback: the relay of a room this PC hosts stops, and the host is told.
    #[test]
    fn a_host_is_told_that_the_relay_of_its_room_is_gone() {
        let _guard = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = leave_lobby();
        let relay = own_relay(0).expect("a relay of our own");
        let at = format!("127.0.0.1:{}", relay.local_addr().port());
        create_room(&at, "RoomHost").expect("a room");
        let local = LocalCoopFrame { pos: [100.0, 200.0, 10.0], ..LocalCoopFrame::default() };
        let mut updates = |n: usize| {
            for _ in 0..n {
                let _ = tick_network_and_peers(&local);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        updates(100);
        assert!(is_active() && !leonida_relay_gone());
        relay.stop();
        // (As if the fourteen seconds before had gone by.)
        updates(100);
        RELAY_WATCH.lock().unwrap().silent_ms += RELAY_SILENT_MS - 300;
        updates(120);
        assert!(is_active() && leonida_relay_gone(), "the session goes on, and says so");
        let _ = leave_lobby();
        assert!(!leonida_relay_gone());
    }

    /// Who is it is said again while the round lasts: a guest cut off for longer than a pass is sent learns it then.
    #[test]
    fn the_host_says_again_who_is_it() {
        let _guard = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = leave_lobby();
        let bound = host_lobby(0, "TagHost").expect("host lobby");
        let port: u16 = bound.rsplit(':').next().unwrap().parse().unwrap();
        let guest = UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)).expect("a socket");
        guest.set_nonblocking(true).unwrap();
        let state = CoopPacket {
            kind: PKT_STATE,
            peer_id: 0x0054_4147,
            name: "Tagged".into(),
            pos: [100.0, 205.0, 10.0],
            health_pct: 100,
            seq: 1,
            ..CoopPacket::default()
        };
        let _ = guest.send_to(&state.encode(), (Ipv6Addr::LOCALHOST, port));
        let local = LocalCoopFrame { pos: [100.0, 200.0, 10.0], ..LocalCoopFrame::default() };
        for _ in 0..200 {
            let _ = tick_network_and_peers(&local);
            if hud_view().is_some_and(|v| !v.players.is_empty()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(start_infected_tag(180, 0));
        // What the start itself sent is read and let go: as if it had been lost.
        std::thread::sleep(Duration::from_millis(50));
        let mut buf = [0u8; 1500];
        while guest.recv(&mut buf).is_ok() {}
        {
            let mut rt = COOP_RUNTIME.lock().unwrap();
            agreed().tag_said_ms = 0;
            let now = coop_now_ms() + TAG_SAID_EVERY_MS;
            host_says_again(&mut rt, now);
            host_says_again(&mut rt, now);
        }
        std::thread::sleep(Duration::from_millis(50));
        let mut said = Vec::new();
        while let Ok(n) = guest.recv(&mut buf) {
            if let Some(MycpPacket::PartySync(p)) = MycpPacket::decode(&buf[..n])
                && let PartySyncMsg::TagState { active, it_peer_id, .. } = p.msg
            {
                said.push((active, it_peer_id));
            }
        }
        assert_eq!(said, [(true, 0x0054_4147)], "once, and who is it");
        // With no more left than a copy may still be sent again, nothing is said.
        {
            let mut rt = COOP_RUNTIME.lock().unwrap();
            agreed().tag_said_ms = 0;
            let now = coop_now_ms() + TAG_SAID_EVERY_MS;
            rt.tag.round_end_ms = now + u64::from(HIT_LIVES_MS);
            host_says_again(&mut rt, now);
        }
        std::thread::sleep(Duration::from_millis(50));
        while let Ok(n) = guest.recv(&mut buf) {
            if let Some(MycpPacket::PartySync(p)) = MycpPacket::decode(&buf[..n]) {
                assert!(!matches!(p.msg, PartySyncMsg::TagState { .. }), "said at the round's end");
            }
        }
        assert!(stop_infected_tag());
        let _ = leave_lobby();
    }

    /// A race over this PC's own loopback, the guest being a socket: the start is said twice, the
    /// view has the countdown, the finish and the standings, and the stop is said.
    #[test]
    fn a_race_is_said_and_shown_and_stopped() {
        let _guard = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = leave_lobby();
        assert!(!start_street_race([0.0; 3], [10.0; 3]) && !leonida_racing(), "without a session");
        let bound = host_lobby(0, "RaceHost").expect("host lobby");
        let port: u16 = bound.rsplit(':').next().unwrap().parse().unwrap();
        let guest = UdpSocket::bind((Ipv6Addr::LOCALHOST, 0)).expect("a socket");
        guest.set_nonblocking(true).unwrap();
        let state = CoopPacket {
            kind: PKT_STATE,
            peer_id: 0x5241_4345,
            name: "Racer".into(),
            pos: [100.0, 205.0, 10.0],
            health_pct: 100,
            seq: 1,
            ..CoopPacket::default()
        };
        let to = (Ipv6Addr::LOCALHOST, port);
        let _ = guest.send_to(&state.encode(), to);
        let local = LocalCoopFrame { pos: [100.0, 200.0, 10.0], ..LocalCoopFrame::default() };
        for _ in 0..200 {
            let _ = tick_network_and_peers(&local);
            if hud_view().is_some_and(|v| !v.players.is_empty()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        // (A waypoint has no height.)
        assert!(start_street_race([100.0, 200.0, 10.0], [100.0, 500.0, 0.0]));
        let actions = tick_network_and_peers(&local);
        assert!(actions.auto_teleport_pos.is_none() && actions.summon_pos.is_none());
        let race = hud_view().and_then(|v| v.race.clone()).expect("the race");
        assert!(matches!(race.phase, HudRacePhase::Countdown { left_ms: 1..=3_000 }), "{race:?}");
        assert!(leonida_racing() && race.finish[1] == 500.0);
        {
            let mut rt = COOP_RUNTIME.lock().unwrap();
            // Half a second on, and the start is said again, once.
            rt.race.countdown_end_ms -= RACE_AGAIN_MS;
            let now = coop_now_ms();
            host_says_again(&mut rt, now);
            host_says_again(&mut rt, now);
            rt.race.countdown_end_ms = now;
        }
        let _ = tick_network_and_peers(&local);
        let race_id = COOP_RUNTIME.lock().unwrap().race.race_id;
        let msg = PartySyncMsg::RaceProgress {
            race_id,
            dist_to_finish_m: 120.0,
            finished: false,
            elapsed_ms: 0,
        };
        let progress = PartySyncPacket { peer_id: 0x5241_4345, seq: 1, flags: 0, msg };
        let _ = guest.send_to(&progress.encode(), to);
        let mut rows = Vec::new();
        for _ in 0..100 {
            let _ = tick_network_and_peers(&local);
            rows = hud_view().and_then(|v| v.race.clone()).map_or(Vec::new(), |r| r.rows);
            if rows.len() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let shown: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.own)).collect();
        assert_eq!(shown, [("Racer", false), ("RaceHost", true)], "the nearer first");
        assert!((rows[1].metres - 300.0).abs() < 1.0 && rows[1].done_ms.is_none());
        assert!(leonida_stop_race());
        let _ = tick_network_and_peers(&local);
        assert!(!leonida_racing());
        let mut said = Vec::new();
        let mut buf = [0u8; 1500];
        while let Ok(n) = guest.recv(&mut buf) {
            if let Some(MycpPacket::PartySync(p)) = MycpPacket::decode(&buf[..n])
                && let PartySyncMsg::RaceControl { phase, .. } = p.msg
            {
                said.push(phase);
            }
        }
        assert_eq!(said, [RACE_PHASE_COUNTDOWN, RACE_PHASE_COUNTDOWN, RACE_PHASE_IDLE]);
        let _ = leave_lobby();
        *agreed() = Agreed::NEW;
    }

    /// In a process of its own ([`a_story_is_played_once_agreed_to`]): Leonida's limits are on or
    /// off for all of one.
    #[test]
    #[ignore = "run by the test below, alone in its process"]
    fn alone_a_guest_agrees_to_a_story_and_it_ends() {
        crate::guard::set(true);
        const HOST: u32 = 0x5354_4F01;
        let host = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("a socket");
        host.set_nonblocking(true).unwrap();
        let to = host.local_addr().unwrap();
        leonida_begin(None, true);
        join_lobby(&to.to_string(), "Guest").expect("join");
        assert!(leonida_at_the_door());
        let local = LocalCoopFrame { pos: [100.0, 200.0, 10.0], ..LocalCoopFrame::default() };
        let mut buf = [0u8; 1500];
        let mut seq = 0u16;
        let mut step = |story: bool, told: Option<bool>| {
            seq += 1;
            let mut from = None;
            while let Ok((_, src)) = host.recv_from(&mut buf) {
                from = Some(src);
            }
            if let Some(src) = from {
                let state = CoopPacket {
                    kind: PKT_STATE,
                    peer_id: HOST,
                    name: "Host".into(),
                    pos: [600.0, 200.0, 10.0],
                    flags: FLAG_IS_HOST | if story { FLAG_STORY_COOP } else { 0 },
                    health_pct: 100,
                    seq,
                    ..CoopPacket::default()
                };
                let _ = host.send_to(&state.encode(), src);
                let mut say = |msg| {
                    let pkt = StorySyncPacket { peer_id: HOST, seq, flags: 0, msg };
                    let _ = host.send_to(&pkt.encode(), src);
                };
                if let Some(story_coop) = told {
                    say(StorySyncMsg::StoryModeConfig {
                        story_coop,
                        max_players: 2,
                        designated_partner_peer_id: 5,
                    });
                }
                say(StorySyncMsg::MissionLifecycle {
                    active: true,
                    script_hash: 7,
                    stage: 1,
                    mission_retry_seq: 0,
                    host_pos: [600.0, 200.0, 10.0],
                    partner_pos: [600.0, 200.0, 10.0],
                    partner_veh_nid: 0,
                    partner_seat: -1,
                });
            }
            std::thread::sleep(Duration::from_millis(12));
            leonida_session_step();
            let mut actions = tick_network_and_peers(&local);
            crate::guard::keep(&mut actions);
            actions
        };
        // At the door: told what it is, and nothing of the host's gets in, for as long as it takes.
        for _ in 0..260 {
            let a = step(true, Some(true));
            assert!(a.peers.is_empty() && a.auto_teleport_pos.is_none());
            assert!(a.mission_lifecycle.is_none() && !story_sync_enabled() && !is_story_coop_mode());
        }
        assert_eq!((leonida_story_offered(), leonida_story()), (Some(2), None));
        assert!(leonida_at_the_door(), "longer than a host may take to say its mode");
        // Yes: beside the host, and its mission comes.
        assert!(leonida_story_yes());
        let (mut beside, mut mission) = (false, false);
        for _ in 0..40 {
            let a = step(true, Some(true));
            beside |= a.auto_teleport_pos.is_some();
            mission |= a.mission_lifecycle.is_some();
        }
        assert!(beside && mission && !leonida_at_the_door());
        assert_eq!((leonida_story_offered(), leonida_story()), (None, Some(2)));
        assert!(is_story_coop_mode() && story_sync_enabled() && is_story_mission_active());
        // The host is done with the story: free roam, and another one is asked about again.
        for _ in 0..40 {
            step(false, Some(false));
        }
        assert!(leonida_story().is_none() && !leonida_at_the_door());
        assert!(!is_story_coop_mode() && !is_story_mission_active() && !story_sync_enabled());
        for _ in 0..40 {
            assert!(step(true, Some(true)).mission_lifecycle.is_none());
        }
        assert_eq!((leonida_story_offered(), leonida_story()), (Some(2), None));
        let _ = leave_lobby();
        assert!(leonida_just_ended() && !leonida_just_ended());
        leonida_over();
        assert!(leonida_story_offered().is_none() && crate::guard::mode() == Free);
    }

    #[test]
    fn a_story_is_played_once_agreed_to() {
        let run = std::process::Command::new(std::env::current_exe().expect("this test"))
            .args(["--exact", "--ignored"])
            .arg("coop::leonida_session_tests::alone_a_guest_agrees_to_a_story_and_it_ends")
            .output()
            .expect("run");
        let said = String::from_utf8_lossy(&run.stdout);
        let why = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success() && said.contains("1 passed"), "{said}{why}");
    }
}
