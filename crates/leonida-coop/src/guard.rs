//! Leonida's limits on a session. Written for Leonida. The engine lets a host, or a packet that
//! says it comes from a server, set a player's money, spawn vehicles, run random effects and pull
//! players about, and its story mode ends the guests' own missions. In Leonida no player can do
//! any of that to another's game, so that a session leaves the player's money and missions, and
//! so the save, alone. On from [`crate::hook::leonida_attach`]; the engine's own tests run
//! without it.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::coop::{
    CoopEventKind, CoopTickActions, RemotePeerRenderState, WS_PED_FLAG_DEAD, WorldEnvSyncCmd,
    WorldNpcCombatStateCmd,
};
use crate::hook::MainThreadCmd;

static ON: AtomicBool = AtomicBool::new(false);

pub(crate) fn set(on: bool) {
    ON.store(on, Ordering::Release);
}

#[inline]
pub(crate) fn on() -> bool {
    ON.load(Ordering::Acquire)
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

/// Leaves of a step's actions what a shared world is made of.
pub(crate) fn keep(actions: &mut CoopTickActions) {
    if on() {
        *actions = allowed(std::mem::take(actions));
    }
}

/// The most messages of a step the player is shown.
const MAX_TOASTS: usize = 8;

/// A step with only what another player may do to this one's game: be there, with their vehicle,
/// their shots and what these do to the two of them; and the host's traffic, time and weather.
/// Everything is named here and the rest is a step's default: a field the engine gains later does
/// nothing until it is looked at and added.
///
/// Left out, and why:
/// - `summon_pos`, `sync_wanted_level`, `party_*`, `chaos_stop`: pulls the player about, gives
///   wanted stars, effects and props;
/// - `story_*`, `mission_*`, `host_mission_objective`, `partner_control`, `cutscene_*`,
///   `screen_fades`, `script_cam_fallback`, `seated_mission_occupants`, `interior_pins`: missions
///   are not played together, and a host could black out the screen or hold the camera;
/// - `door_sync`: the title keeps the state of its doors;
/// - `world_npc_damage`, `world_veh_damage_from_guest`: a guest names any character or car of the
///   host's, a mission's too, and the host's player is blamed (stars, statistics). A guest's
///   shots are fired in the host's world anyway (`incoming_gunshots`);
/// - `synced_radio_station`: sets this player's own station.
fn allowed(from: CoopTickActions) -> CoopTickActions {
    CoopTickActions {
        // The engine's own step and its own characters to take away.
        tick_dt_s: from.tick_dt_s,
        despawn_entities: from.despawn_entities,
        toasts: from.toasts.into_iter().take(MAX_TOASTS).collect(),
        host_migrated_to: from.host_migrated_to,
        // The other players.
        peers: from
            .peers
            .into_iter()
            .map(|p| RemotePeerRenderState {
                bind_to_story_partner: false,
                is_designated_story_partner: false,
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
        // The host's traffic and passers-by, without its missions' cast.
        world_sync_clear: from.world_sync_clear,
        world_sync_entities: from.world_sync_entities.map(|mut all| {
            all.retain(|e| !e.is_mission());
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
        ..CoopTickActions::default()
    }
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

    /// Everything a host, a guest or a packet can put in a step, all at once. Every field is
    /// named, without `..`: a new one does not compile until it is filled here, and looked at
    /// below.
    fn hostile() -> CoopTickActions {
        let at = [500.0, 500.0, 20.0];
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
            mission_lifecycle: Some(MissionLifecycleCmd::default()),
            partner_control: vec![PartnerControlCmd::default()],
            mission_feeds: vec![MissionFeedCmd::default()],
            mission_blips: Some(vec![]),
            door_sync: Some(vec![]),
            interior_pins: vec![InteriorPinCmd::default()],
            mission_objects: Some(vec![]),
            screen_fades: vec![ScreenFadeCmd::default()],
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
        }
    }

    #[test]
    fn of_a_hostile_step_only_the_shared_world_is_left() {
        // Every field again: what a new one becomes has to be written down here.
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
        } = allowed(hostile());

        // The players, their vehicles and shots, the traffic, the time and the weather.
        assert!(peers.is_empty() && despawn_entities == [0x2_0000] && tick_dt_s == 0.05);
        assert_eq!((sync_clock, sync_weather), (Some((3, 4)), Some(5)));
        assert_eq!((incoming_gunshots.len(), incoming_explosions.len()), (1, 1));
        assert_eq!((incoming_veh_damage.len(), incoming_veh_ownership.len()), (1, 1));
        assert!(world_sync_clear && host_migrated_to.is_some() && auto_teleport_pos.is_some());
        assert_eq!(toasts.len(), MAX_TOASTS);
        let kinds: Vec<_> = events.into_iter().map(|e| e.kind).collect();
        assert!(matches!(
            kinds[..],
            [CoopEventKind::EmoteTrigger { .. }, CoopEventKind::Explosion { .. }]
        ));
        let traffic = world_sync_entities.expect("the traffic");
        assert_eq!(traffic.iter().map(|e| e.net_id).collect::<Vec<_>>(), [1]);
        assert_eq!(world_npc_combat_states[0].flags, WS_PED_FLAG_DEAD);
        let env = world_env_sync.expect("the time and the weather");
        assert_eq!((env.weather_id, env.hour, env.minute), (3, 5, 6));
        assert!(!env.clock_paused && !env.snow_active, "these would stay");

        // And nothing else.
        assert!(summon_pos.is_none() && sync_wanted_level.is_none());
        assert!(story_enemy_hits.is_empty() && story_mission_vehicles.is_empty());
        assert!(party_chaos_events.is_empty() && party_spooner_batches.is_empty() && !chaos_stop);
        assert!(!cutscene_paused && cutscene_cmd.is_none() && !cutscene_skip_triggered);
        assert!(world_npc_damage.is_empty() && world_veh_damage_from_guest.is_empty());
        assert!(synced_radio_station.is_none() && host_mission_objective.is_none());
        assert!(mission_veh_claims.is_empty() && !mission_retry_flush);
        assert!(mission_lifecycle.is_none() && partner_control.is_empty());
        assert!(mission_feeds.is_empty() && mission_blips.is_none() && mission_objects.is_none());
        assert!(door_sync.is_none() && interior_pins.is_empty());
        assert!(screen_fades.is_empty() && script_cam_fallback.is_none());
        assert!(seated_mission_occupants.is_none());
    }
}
