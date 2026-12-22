//! What « share everything » adds to what always passes: written for friends, who may then pull each
//! other about, change each other's stars, sky and gravity, and hit what is in the host's world.
//! On by default; without it only what [`super::allowed`] names passes, for a session with people
//! one does not know.
//!
//! Open is not without limits. What is asked for comes from somebody who is in the session and
//! seen in it, the numbers are numbers a game can take, nothing comes faster than a game can do,
//! no screen or camera is held for long, and what it changed is given back when the session ends
//! or the switch is turned off (`hook::leonida_give_back`).

use std::time::{Duration, Instant};

use menyoo_mp_proto::{MAX_THINGS, ShareMsg, Thing, ThingKind};

use super::{Mode, NEAR_HOST_M, Player, within};
use crate::coop::{
    CoopCutsceneCmd, CoopTickActions, PARTNER_CTRL_ROLE_SWAP, PartnerControlCmd, PartyChaosCmd, ScriptCamFallbackCmd,
    StoryEnemyHitCmd, WorldEnvSyncCmd, WorldNpcDamageCmd,
};
use crate::share::SharedCmd;

/// The engine's random effects that pass, by their number. The others give a weapon, a look or a
/// walk that would stay in the save (2, 3, 4), make vehicles nobody takes away (0, 1), arm the
/// passers-by (15), are undone at once by the host's own time and weather (7, 9), or do nothing
/// here (13, 16, 19).
pub const EFFECTS: [u8; 9] = [
    8,  // a coloured sky
    10, // moon gravity
    12, // slow motion
    11, // everything faster
    17, // the player tiny or giant
    14, // the cars around jump
    5,  // the cars around in other colours
    6,  // the passers-by in other clothes
    18, // three meteors, 24 m away at least
];

/// The longest an effect lasts, and the least time between two.
const EFFECT_MAX_MS: u32 = 60_000;
const EFFECT_EVERY: Duration = Duration::from_secs(2);
/// « Everybody here » takes this player at most this often, and next to the host only.
const SUMMON_EVERY: Duration = Duration::from_secs(10);
const SUMMON_NEAR_M: f32 = 30.0;
/// Stars change at most this often; for this long after this player lost some, nobody gives them
/// back: their game has not heard of it yet.
const STARS_EVERY: Duration = Duration::from_secs(1);
const STARS_LOST: Duration = Duration::from_secs(3);
/// The most stars the title shows.
const MOST_STARS: u8 = 5;
/// The most one hit takes of a passer-by or a vehicle of the host's, and how many count at an
/// update: a carful of players with automatic weapons.
const HIT_MAX: f32 = 500.0;
const HITS: usize = 16;
/// How far from a player what they hit in a story may be, in metres.
const HIT_NEAR_M: f32 = 300.0;
/// A host's scene is let go this long after its last word, or when it lasts longer than any; then
/// for this long none begins.
const SCENE_SILENCE: Duration = Duration::from_secs(8);
const SCENE_MAX: Duration = Duration::from_secs(15 * 60);
const SCENE_REST: Duration = Duration::from_secs(10);

/// Takes out of `from` what passes with everything shared, in a session of `mode`.
pub(super) fn opened(from: &mut CoopTickActions, mode: Mode) -> CoopTickActions {
    if mode == Mode::Door {
        return CoopTickActions::default();
    }
    let take_all = CoopTickActions {
        summon_pos: from.summon_pos.take(),
        sync_wanted_level: from.sync_wanted_level.take(),
        party_chaos_events: std::mem::take(&mut from.party_chaos_events),
        chaos_stop: from.chaos_stop,
        party_spooner_batches: std::mem::take(&mut from.party_spooner_batches),
        synced_radio_station: from.synced_radio_station.take(),
        world_npc_damage: std::mem::take(&mut from.world_npc_damage),
        world_veh_damage_from_guest: std::mem::take(&mut from.world_veh_damage_from_guest),
        world_npc_combat_states: from.world_npc_combat_states.clone(),
        world_env_sync: from.world_env_sync,
        ..CoopTickActions::default()
    };
    match mode {
        Mode::StoryGuest => CoopTickActions {
            cutscene_cmd: from.cutscene_cmd.take(),
            cutscene_paused: from.cutscene_paused,
            cutscene_skip_triggered: from.cutscene_skip_triggered,
            script_cam_fallback: from.script_cam_fallback.take(),
            partner_control: std::mem::take(&mut from.partner_control),
            ..take_all
        },
        Mode::StoryHost => CoopTickActions {
            cutscene_paused: from.cutscene_paused,
            cutscene_skip_triggered: from.cutscene_skip_triggered,
            story_enemy_hits: std::mem::take(&mut from.story_enemy_hits),
            mission_veh_claims: std::mem::take(&mut from.mission_veh_claims),
            ..take_all
        },
        Mode::Free | Mode::Door => take_all,
    }
}

/// Puts what [`opened`] took back among what passes anyway.
pub(super) fn with(kept: CoopTickActions, more: CoopTickActions) -> CoopTickActions {
    CoopTickActions {
        summon_pos: more.summon_pos,
        sync_wanted_level: more.sync_wanted_level,
        party_chaos_events: more.party_chaos_events,
        chaos_stop: more.chaos_stop,
        party_spooner_batches: more.party_spooner_batches,
        synced_radio_station: more.synced_radio_station,
        world_npc_damage: more.world_npc_damage,
        world_veh_damage_from_guest: more.world_veh_damage_from_guest,
        world_npc_combat_states: more.world_npc_combat_states,
        world_env_sync: more.world_env_sync,
        cutscene_cmd: more.cutscene_cmd,
        cutscene_paused: more.cutscene_paused,
        cutscene_skip_triggered: more.cutscene_skip_triggered,
        script_cam_fallback: more.script_cam_fallback,
        partner_control: more.partner_control,
        story_enemy_hits: more.story_enemy_hits,
        mission_veh_claims: more.mission_veh_claims,
        ..kept
    }
}

/// The host's scene this player's game shows; its camera alone has the number 0.
#[derive(Clone, Copy, Debug)]
struct Scene {
    hash: u32,
    since: Instant,
    heard: Instant,
}

/// What this game already took of it: how much of what [`opened`] lets through counts.
pub(super) struct Open {
    summoned: Option<Instant>,
    effect: Option<Instant>,
    stars_at: Option<Instant>,
    /// This player's own stars at the last update, and when they last lost some.
    stars: u8,
    lost: Option<Instant>,
    scene: Option<Scene>,
    scene_rest: Option<Instant>,
    /// The host's map of objects ([`Open::map`]), its number of the last one, and when it was said.
    map: Vec<Thing>,
    map_id: u16,
    map_said: Option<Instant>,
}

impl Open {
    pub(super) const NEW: Open = Open {
        summoned: None,
        effect: None,
        stars_at: None,
        stars: 0,
        lost: None,
        scene: None,
        scene_rest: None,
        map: Vec::new(),
        map_id: 0,
        map_said: None,
    };

    /// Keeps of `actions` what somebody of those `there`, seen in the world, asks for, within its
    /// limits. `stars`: this player's own now.
    pub(super) fn hold(
        &mut self,
        actions: &mut CoopTickActions,
        there: &[Player],
        (mode, stars): (Mode, u8),
        now: Instant,
    ) {
        let host = there.iter().find(|p| p.host).copied();
        let rested = |last: Option<Instant>, for_: Duration| {
            last.is_none_or(|at| now.saturating_duration_since(at) >= for_)
        };

        if stars < self.stars {
            self.lost = Some(now);
        }
        self.stars = stars;
        // The host's go to the guests, a guest's to the host.
        actions.sync_wanted_level = actions.sync_wanted_level.map(|s| s.min(MOST_STARS)).filter(|s| {
            !there.is_empty()
                && rested(self.stars_at, STARS_EVERY)
                && (*s <= stars || rested(self.lost, STARS_LOST))
        });
        if actions.sync_wanted_level.is_some() {
            self.stars_at = Some(now);
        }

        actions.summon_pos = actions.summon_pos.take().filter(|(_, to)| {
            host.is_some_and(|h| within(h.at, *to, SUMMON_NEAR_M)) && rested(self.summoned, SUMMON_EVERY)
        });
        if actions.summon_pos.is_some() {
            self.summoned = Some(now);
        }

        actions.party_chaos_events.retain_mut(|e| {
            let passes = host.is_some() && EFFECTS.contains(&e.event_id) && rested(self.effect, EFFECT_EVERY);
            if passes {
                self.effect = Some(now);
                *e = PartyChaosCmd { duration_ms: e.duration_ms.min(EFFECT_MAX_MS), ..*e };
            }
            passes
        });

        let hit = |damage: f32| damage.is_finite() && damage > 0.0;
        actions.world_npc_damage.retain_mut(|d: &mut WorldNpcDamageCmd| {
            d.damage = if hit(d.damage) { d.damage.min(HIT_MAX) } else { 0.0 };
            d.damage > 0.0 && there.iter().any(|p| p.id == d.attacker_peer_id)
        });
        actions.world_npc_damage.truncate(HITS);
        actions.world_veh_damage_from_guest.retain(|d| hit(d.1) && !there.is_empty());
        actions.world_veh_damage_from_guest.iter_mut().for_each(|d| d.1 = d.1.min(HIT_MAX));
        actions.world_veh_damage_from_guest.truncate(HITS);
        actions.story_enemy_hits.retain_mut(|h: &mut StoryEnemyHitCmd| {
            h.damage = if hit(h.damage) { h.damage.min(HIT_MAX) } else { 0.0 };
            h.damage > 0.0 && there.iter().any(|p| within(p.at, h.pos, HIT_NEAR_M))
        });
        actions.story_enemy_hits.truncate(HITS);
        actions.mission_veh_claims.retain(|c| there.iter().any(|p| p.id == c.0));

        // Put beside the host's partner's place; not made another character: the title's own switch
        // of characters is not one a session can undo.
        actions.partner_control.retain_mut(|c: &mut PartnerControlCmd| {
            c.model_hash = 0;
            let known = c.kind <= PARTNER_CTRL_ROLE_SWAP && c.heading.is_finite();
            known && host.is_some_and(|h| within(h.at, c.pos, NEAR_HOST_M))
        });
        if host.is_none() {
            (actions.synced_radio_station, actions.world_env_sync) = (
                actions.synced_radio_station.filter(|_| !there.is_empty()),
                actions.world_env_sync.map(|e| WorldEnvSyncCmd { clock_paused: false, snow_active: false, ..e }),
            );
            actions.world_npc_combat_states.clear();
        }
        actions.world_npc_combat_states.truncate(4 * HITS);
        if mode == Mode::StoryGuest {
            self.scene(actions, host, now);
        }
        self.map(actions, host, now);
    }

    /// The host's scenes and camera: from the host only, and let go when it says nothing more of
    /// them.
    fn scene(&mut self, actions: &mut CoopTickActions, host: Option<Player>, now: Instant) {
        let near = |at: [f32; 3]| host.is_some_and(|h| within(h.at, at, NEAR_HOST_M));
        let rests = self.scene_rest.is_some_and(|until| now < until);
        match actions.cutscene_cmd {
            Some(CoopCutsceneCmd::Start { scene_hash, origin, yaw_deg, .. }) => {
                // A scene of the game's own places has no origin.
                let placed = origin == [0.0; 3] || near(origin);
                if rests || host.is_none() || !placed || !yaw_deg.is_finite() {
                    actions.cutscene_cmd = None;
                } else {
                    self.scene = Some(Scene { hash: scene_hash, since: now, heard: now });
                }
            }
            Some(CoopCutsceneCmd::SyncTime { scene_hash, .. }) => match &mut self.scene {
                Some(scene) if scene.hash == scene_hash => scene.heard = now,
                _ => actions.cutscene_cmd = None,
            },
            Some(CoopCutsceneCmd::Stop { .. }) => self.scene = None,
            None => {}
        }
        let camera = |c: &ScriptCamFallbackCmd| {
            let [.., at] = c.mat_cols;
            c.mat_cols.iter().flatten().all(|v| v.is_finite()) && near([at[0], at[1], at[2]])
        };
        actions.script_cam_fallback = actions.script_cam_fallback.filter(|c| !c.active || !rests && camera(c));
        if actions.script_cam_fallback.is_some_and(|c| c.active) {
            self.scene.get_or_insert(Scene { hash: 0, since: now, heard: now }).heard = now;
        }
        if let Some(scene) = self.scene {
            let silent = now.saturating_duration_since(scene.heard) >= SCENE_SILENCE;
            let endless = now.saturating_duration_since(scene.since) >= SCENE_MAX;
            if silent || endless || host.is_none() {
                (self.scene, self.scene_rest) = (None, Some(now + SCENE_REST));
                actions.cutscene_cmd = Some(CoopCutsceneCmd::Stop { scene_hash: scene.hash });
            }
        }
        if self.scene.is_none() {
            (actions.cutscene_paused, actions.script_cam_fallback) = (false, None);
        }
    }

    /// The map of objects a host of the original engine sends in pieces, said again each second as
    /// one of ours says its own, so that what holds those holds it and it goes with the host.
    fn map(&mut self, actions: &mut CoopTickActions, host: Option<Player>, now: Instant) {
        let pieces = std::mem::take(&mut actions.party_spooner_batches);
        let Some(Player { id: host, .. }) = host else {
            self.map.clear();
            return;
        };
        let changed = !pieces.is_empty();
        for piece in pieces {
            if piece.clear_existing {
                self.map.clear();
            }
            for prop in piece.props {
                if self.map.len() >= MAX_MAP || prop.model_hash == 0 {
                    break;
                }
                self.map_id = self.map_id.wrapping_add(1).max(1);
                let [pitch, roll, heading] = prop.rot_deg;
                self.map.push(Thing {
                    id: self.map_id,
                    model: prop.model_hash,
                    pos: prop.pos,
                    turn: [heading, pitch, roll],
                    ..Thing::default()
                });
            }
        }
        let due = self.map_said.is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(1));
        if changed || due && !self.map.is_empty() {
            self.map_said = Some(now);
            let msg = ShareMsg::Things { kind: ThingKind::Object, things: self.map.clone() };
            actions.shared.push(SharedCmd { peer_id: host, msg });
        }
    }
}

/// The most objects of a host's map: what [`super::most`] takes of one player.
const MAX_MAP: usize = 80;
const _: () = assert!(MAX_MAP >= MAX_THINGS);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coop::PartySpoonerBatchCmd;
    use menyoo_mp_proto::SpoonerPropEntry;

    const HOST: [f32; 3] = [500.0, 500.0, 20.0];

    const THERE: [Player; 1] = [Player { id: 7, at: HOST, host: true }];
    const STORY: (Mode, u8) = (Mode::StoryGuest, 0);

    fn fresh() -> Open {
        Open::NEW
    }

    /// All a host may ask for.
    fn asked() -> CoopTickActions {
        CoopTickActions {
            summon_pos: Some(("H".into(), HOST)),
            sync_wanted_level: Some(6),
            party_chaos_events: vec![PartyChaosCmd { event_id: 10, seed: 0, duration_ms: u32::MAX, interval_ms: 0 }],
            synced_radio_station: Some(5),
            world_npc_damage: vec![WorldNpcDamageCmd {
                attacker_peer_id: 7,
                net_ent_id: 1,
                damage: 9_000.0,
                weapon_hash: 1,
                lethal: true,
            }],
            world_veh_damage_from_guest: vec![(1, 9_000.0, 0)],
            partner_control: vec![PartnerControlCmd { kind: 0, pos: HOST, model_hash: 5, ..Default::default() }],
            cutscene_cmd: Some(CoopCutsceneCmd::Start {
                scene_hash: 9,
                playback_list_hash: 0,
                time_ms: 0,
                origin: HOST,
                yaw_deg: 0.0,
            }),
            cutscene_paused: true,
            party_spooner_batches: vec![PartySpoonerBatchCmd {
                clear_existing: false,
                props: vec![SpoonerPropEntry { model_hash: 3, pos: HOST, rot_deg: [1.0, 2.0, 3.0] }; 16],
            }],
            ..CoopTickActions::default()
        }
    }

    #[test]
    fn what_a_friend_asks_for_passes_within_its_limits() {
        let (mut open, now) = (Open::NEW, Instant::now());
        let mut a = asked();
        open.hold(&mut a, &THERE, STORY, now);
        assert_eq!((a.sync_wanted_level, a.synced_radio_station), (Some(MOST_STARS), Some(5)));
        assert!(a.summon_pos.is_some() && a.cutscene_cmd.is_some() && a.cutscene_paused);
        assert_eq!(a.party_chaos_events[0].duration_ms, EFFECT_MAX_MS);
        assert_eq!((a.world_npc_damage[0].damage, a.world_veh_damage_from_guest[0].1), (HIT_MAX, HIT_MAX));
        assert_eq!(a.partner_control[0].model_hash, 0, "put there, not made another");
        assert!(a.party_spooner_batches.is_empty(), "never by the engine's own way");
        let ShareMsg::Things { kind: ThingKind::Object, things } = &a.shared[0].msg else { panic!() };
        assert_eq!((a.shared[0].peer_id, things.len(), things[0].turn), (7, 16, [3.0, 1.0, 2.0]));
        // At once again: not taken about, no other effect.
        let mut a = asked();
        open.hold(&mut a, &THERE, STORY, now + Duration::from_millis(500));
        assert!(a.summon_pos.is_none() && a.party_chaos_events.is_empty() && a.sync_wanted_level.is_none());
        let mut a = asked();
        open.hold(&mut a, &THERE, STORY, now + SUMMON_EVERY);
        assert!(a.summon_pos.is_some() && a.party_chaos_events.len() == 1);
    }

    #[test]
    fn nothing_passes_for_somebody_who_is_not_there() {
        let mut a = asked();
        fresh().hold(&mut a, &[], STORY, Instant::now());
        assert!(a.summon_pos.is_none() && a.sync_wanted_level.is_none() && a.party_chaos_events.is_empty());
        assert!(a.synced_radio_station.is_none() && a.world_npc_damage.is_empty() && a.shared.is_empty());
        assert!(a.world_veh_damage_from_guest.is_empty() && a.partner_control.is_empty());
        assert!(a.cutscene_cmd.is_none() && !a.cutscene_paused);
        // What only a host may ask for, with another guest there and no host.
        let mut a = asked();
        fresh().hold(&mut a, &[Player { id: 8, at: HOST, host: false }], STORY, Instant::now());
        assert!(a.summon_pos.is_none() && a.party_chaos_events.is_empty() && a.partner_control.is_empty());
        assert!(a.cutscene_cmd.is_none() && a.shared.is_empty());
        assert!(a.world_npc_damage.is_empty(), "in the name of player 7, who is not there");
    }

    #[test]
    fn numbers_that_are_none_and_effects_that_would_stay_do_not_pass() {
        let mut a = asked();
        a.summon_pos = Some(("H".into(), [f32::NAN; 3]));
        a.party_chaos_events = (0..=255)
            .filter(|id| !EFFECTS.contains(id))
            .map(|event_id| PartyChaosCmd { event_id, seed: 0, duration_ms: 1, interval_ms: 0 })
            .collect();
        a.world_npc_damage[0].damage = f32::NAN;
        a.world_veh_damage_from_guest = vec![(1, f32::NAN, 0), (1, f32::INFINITY, 0), (1, -5.0, 0)];
        a.partner_control[0].pos = [90_000.0; 3];
        a.script_cam_fallback =
            Some(ScriptCamFallbackCmd { active: true, mat_cols: [[f32::NAN; 4]; 4], fov_deg: 50.0 });
        fresh().hold(&mut a, &THERE, STORY, Instant::now());
        assert!(a.summon_pos.is_none() && a.party_chaos_events.is_empty() && a.partner_control.is_empty());
        assert!(a.world_npc_damage.is_empty() && a.world_veh_damage_from_guest.is_empty());
        assert!(a.script_cam_fallback.is_none());
    }

    #[test]
    fn a_scene_ends_when_its_host_says_nothing_more_or_never_ends_it() {
        let (mut open, start) = (Open::NEW, Instant::now());
        let at = |s: u64| start + Duration::from_secs(s);
        open.hold(&mut asked(), &THERE, STORY, start);
        let say = |cmd| CoopTickActions { cutscene_cmd: cmd, cutscene_paused: true, ..CoopTickActions::default() };
        let sync = || say(Some(CoopCutsceneCmd::SyncTime { scene_hash: 9, time_ms: 1 }));
        let mut a = sync();
        open.hold(&mut a, &THERE, STORY, at(5));
        assert!(a.cutscene_cmd.is_some() && a.cutscene_paused);
        let mut a = say(None);
        open.hold(&mut a, &THERE, STORY, at(12));
        assert!(a.cutscene_cmd.is_none() && a.cutscene_paused, "seven seconds without a word");
        let mut a = say(None);
        open.hold(&mut a, &THERE, STORY, at(13));
        assert!(a.cutscene_cmd == Some(CoopCutsceneCmd::Stop { scene_hash: 9 }) && !a.cutscene_paused);
        // Not again at once, nor may it go on for ever.
        let mut a = asked();
        open.hold(&mut a, &THERE, STORY, at(14));
        assert!(a.cutscene_cmd.is_none() && !a.cutscene_paused);
        open.hold(&mut asked(), &THERE, STORY, at(30));
        let stopped = (31..2_000).find(|s| {
            let mut a = sync();
            open.hold(&mut a, &THERE, STORY, at(*s));
            matches!(a.cutscene_cmd, Some(CoopCutsceneCmd::Stop { .. }))
        });
        assert_eq!(stopped, Some(30 + SCENE_MAX.as_secs()));
        // The host leaves in the middle of one.
        open.hold(&mut asked(), &THERE, STORY, at(3_000));
        let mut a = say(None);
        open.hold(&mut a, &[], STORY, at(3_001));
        assert!(matches!(a.cutscene_cmd, Some(CoopCutsceneCmd::Stop { .. })) && !a.cutscene_paused);
    }

    #[test]
    fn stars_a_player_lost_are_not_given_back_at_once() {
        let (mut open, start) = (Open::NEW, Instant::now());
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut ask = |stars, given, now| {
            let mut a = CoopTickActions { sync_wanted_level: Some(given), ..CoopTickActions::default() };
            open.hold(&mut a, &[Player { host: false, ..THERE[0] }], (Mode::Free, stars), now);
            a.sync_wanted_level
        };
        assert_eq!(ask(0, 3, at(0)), Some(3), "a guest's go to the host");
        assert_eq!(ask(3, 3, at(1_500)), Some(3));
        assert_eq!(ask(0, 3, at(3_000)), None, "the guest has not heard that they are gone");
        assert_eq!(ask(0, 0, at(4_000)), Some(0), "fewer always");
        assert_eq!(ask(0, 2, at(6_100)), Some(2));
    }

    #[test]
    fn a_hosts_map_is_said_again_until_it_is_cleared() {
        let (mut open, start) = (Open::NEW, Instant::now());
        let mut said = |clear: bool, props: usize, ms| {
            let prop = SpoonerPropEntry { model_hash: 3, pos: HOST, rot_deg: [0.0; 3] };
            let batch = PartySpoonerBatchCmd { clear_existing: clear, props: vec![prop; props] };
            let batches = if clear || props > 0 { vec![batch] } else { Vec::new() };
            let mut a = CoopTickActions { party_spooner_batches: batches, ..CoopTickActions::default() };
            open.hold(&mut a, &THERE, STORY, start + Duration::from_millis(ms));
            a.shared.first().map(|c| match &c.msg {
                ShareMsg::Things { things, .. } => things.len(),
                other => panic!("{other:?}"),
            })
        };
        assert_eq!(said(false, 0, 0), None);
        assert_eq!(said(false, 10, 10), Some(10));
        assert_eq!(said(false, 200, 20), Some(MAX_MAP));
        assert_eq!(said(false, 0, 500), None);
        assert_eq!(said(false, 0, 1_020), Some(MAX_MAP));
        assert_eq!(said(true, 0, 1_100), Some(0), "that it is empty, once");
        assert_eq!(said(false, 0, 3_000), None);
    }
}
