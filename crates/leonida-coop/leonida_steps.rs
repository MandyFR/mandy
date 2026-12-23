// What a session does last, in the file of the last steps (`leonida_loader::last_steps`): included into `hook.rs`.
// Written for Leonida. A host's game ended in the middle of a fight, twice dead and twice back, and nothing said where it
// was: no report, no line, and its log gone with the next start. A step is said before it is taken, and what happens to
// this player gets a line. No name, no address.

/// Where the engine is in its update.
fn now_in(place: &str) {
    leonida_loader::last_steps::at(place);
}

/// This player, as far as their own game is concerned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ThisPlayer {
    /// The title's number of their character: none while there is none.
    character: u32,
    dead: bool,
    /// The title loads, or the screen is black.
    loads: bool,
    others: usize,
    /// Their world is everybody's.
    hosts: bool,
}

static THIS_PLAYER: Mutex<ThisPlayer> = Mutex::new(ThisPlayer { character: 0, dead: false, loads: false, others: 0, hosts: false });

impl ThisPlayer {
    fn now(base: u64, rvas: &RvaTable) -> Self {
        Self {
            character: read_local_ped(base, rvas).map_or(0, |ped| entity_number(rvas, ped)),
            dead: COOP_LOCAL_DEATH_REPORTED.load(Ordering::Relaxed),
            // (As the step just before found it.)
            loads: COOP_TRANSITION_SETTLE_TICKS.load(Ordering::Relaxed) == 45,
            others: crate::coop::leonida_players_there(),
            hosts: crate::coop::is_world_sync_authority(),
        }
    }

    /// What there is to say of it after `before`.
    fn since(&self, before: &Self) -> Vec<String> {
        let mut said = Vec::new();
        if (self.others, self.hosts) != (before.others, before.hosts) {
            said.push(format!("{} other players, this world is {}", self.others, if self.hosts { "everybody's" } else { "the host's" }));
        }
        if self.dead != before.dead {
            said.push(if self.dead { "this player died" } else { "this player lives again" }.to_owned());
        }
        if self.loads != before.loads {
            said.push(if self.loads { "the title loads, or its screen is black" } else { "the title has loaded" }.to_owned());
        }
        if self.character != before.character {
            said.push(format!("this player's character is number {}, it was {}", self.character, before.character));
        }
        said
    }
}

fn say_what_became_of_the_player(base: u64, rvas: &RvaTable) {
    let now = ThisPlayer::now(base, rvas);
    let before = std::mem::replace(&mut *THIS_PLAYER.lock().unwrap_or_else(|e| e.into_inner()), now);
    for what in now.since(&before) {
        leonida_loader::last_steps::said(format_args!("online: {what}"));
    }
}

/// A hit another player says they landed on this one: what it takes, and what is left. Before it is taken: the title
/// answers a death with a good deal of its own.
fn say_a_hit(base: u64, rvas: &RvaTable, ped: u64, damage: f32, lethal: bool) {
    let left = read_ped_health_inner(base, rvas, ped, 0).map_or(-1.0, |(now, _)| now);
    let kills = if lethal { ", said to kill" } else { "" };
    leonida_loader::last_steps::said(format_args!("online: another player's hit takes {damage:.0} of {left:.0}{kills}"));
}

#[cfg(test)]
mod leonida_steps_tests {
    use super::*;

    #[test]
    fn a_death_and_what_follows_are_said_once_each() {
        let alive = ThisPlayer { character: 7, others: 1, hosts: true, ..Default::default() };
        assert!(alive.since(&alive).is_empty());
        let died = ThisPlayer { dead: true, ..alive };
        assert_eq!(died.since(&alive), ["this player died"]);
        let loads = ThisPlayer { loads: true, character: 0, ..died };
        assert_eq!(loads.since(&died), ["the title loads, or its screen is black", "this player's character is number 0, it was 7"]);
        let back = ThisPlayer { character: 9, ..alive };
        assert_eq!(
            back.since(&loads),
            ["this player lives again", "the title has loaded", "this player's character is number 9, it was 0"]
        );
        assert_eq!(ThisPlayer { others: 0, ..back }.since(&back), ["0 other players, this world is everybody's"]);
    }

    /// A round is fired on both PCs, and its shooter tells what it did: it takes life by one of the two only.
    #[test]
    fn a_hit_between_players_counts_where_it_was_fired() {
        let [me, friend, passer_by] = [0x10_0000, 0x20_0000, 0x30_0000];
        let there = [friend, 0, 0];
        assert_eq!(may_hurt_between_players(me, friend, me, &there), Some(true), "found here, and sent");
        assert_eq!(may_hurt_between_players(friend, me, me, &there), Some(false), "theirs to say");
        for (attacker, victim) in [(me, passer_by), (passer_by, me), (friend, passer_by), (passer_by, friend), (me, me), (0, me)] {
            assert_eq!(may_hurt_between_players(attacker, victim, me, &there), None, "{attacker:#x} on {victim:#x}");
        }
        // Not while the players leave each other alone: the table is empty then.
        assert_eq!(may_hurt_between_players(friend, me, 0, &[0; 3]), None);
        assert_eq!(may_hurt_between_players(friend, me, me, &[0; 3]), None);
    }
}
