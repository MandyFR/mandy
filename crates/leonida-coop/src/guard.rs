//! Leonida's limits on a session. Written for Leonida. The engine lets a host, or a packet that
//! says it comes from a server, set a player's money, spawn vehicles, run random effects and pull
//! players about, and its story mode ends the guests' own missions. In Leonida no player can do
//! any of that to another's game, so that a session leaves the player's money and missions, and
//! so the save, alone. On from [`crate::hook::leonida_attach`]; the engine's own tests run
//! without it.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::coop::CoopTickActions;
use crate::hook::MainThreadCmd;

static ON: AtomicBool = AtomicBool::new(false);

pub(crate) fn set(on: bool) {
    ON.store(on, Ordering::Release);
}

#[inline]
pub(crate) fn on() -> bool {
    ON.load(Ordering::Acquire)
}

/// Whether a queued command is one no other player may give.
pub(crate) fn refuses(cmd: &MainThreadCmd) -> bool {
    on() && from_outside(cmd)
}

/// The commands only a packet queues (Leonida's tab never does).
fn from_outside(cmd: &MainThreadCmd) -> bool {
    matches!(
        cmd,
        MainThreadCmd::ServerSetCash { .. }
            | MainThreadCmd::ServerSpawnVehicle { .. }
            | MainThreadCmd::TeleportSafe(_)
            | MainThreadCmd::TeleportExact3D(_)
    )
}

/// Takes out of a step's actions what no player may do to another's game.
pub(crate) fn keep(actions: &mut CoopTickActions) {
    if on() {
        strip(actions);
    }
}

/// The host's effects and props, its wanted level, its summons, its cutscenes and its missions.
fn strip(actions: &mut CoopTickActions) {
    actions.party_chaos_events.clear();
    actions.party_spooner_batches.clear();
    actions.sync_wanted_level = None;
    actions.summon_pos = None;
    actions.cutscene_cmd = None;
    actions.cutscene_paused = false;
    actions.cutscene_skip_triggered = false;
    actions.mission_lifecycle = None;
    actions.mission_retry_flush = false;
    actions.partner_control.clear();
}

// The switch is one for the process and the engine's own tests run beside these: never set here.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_vehicles_and_teleports_from_outside_are_refused_and_leaving_is_not() {
        assert!(from_outside(&MainThreadCmd::ServerSetCash {
            cash: 0,
            bank: 0
        }));
        assert!(from_outside(&MainThreadCmd::TeleportSafe([0.0; 3])));
        assert!(!from_outside(&MainThreadCmd::CoopLeaveLobby));
    }

    #[test]
    fn a_hosts_wanted_level_and_summons_do_not_reach_the_player() {
        let mut a = CoopTickActions {
            sync_wanted_level: Some(5),
            summon_pos: Some(("x".into(), [1.0; 3])),
            sync_clock: Some((12, 0)),
            ..Default::default()
        };
        strip(&mut a);
        assert!(a.sync_wanted_level.is_none() && a.summon_pos.is_none());
        assert_eq!(
            a.sync_clock,
            Some((12, 0)),
            "the shared world keeps its time of day"
        );
    }
}
