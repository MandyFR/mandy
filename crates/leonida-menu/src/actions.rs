//! What the title's own scripts would have to do: god mode, wanted level,
//! vehicles, weapons, teleports, time and weather. A trainer for a RAGE
//! title does these by calling the script engine's natives; the runtime
//! cannot do that for this title yet (`docs/mod-menu.md` says what was
//! looked for in the executable and why it was not found). The menu's
//! items for them go through [`GameActions`], and the backend there is
//! today is [`NotYet`], which answers every one with the reason, except the
//! teleports: [`Player`] does those by writing the player's position into the
//! title's memory (`knobs::PlayerHook`), when the runtime found where it is.
//! With the trainer on at the start (or `LEONIDA_GAME_ACTIONS=1`) the runtime
//! also lends a `knobs::GameHook`: wanted level, time of day, weather and the
//! title's own cheats, run by the title's own code on its own thread;
//! [`Player`] asks it first. Without it, a script feature says
//! [`OFF_THIS_RUN`].

use crate::knobs::{self, NO_PLAYER};
use crate::model::{Id, Value};
use crate::shelf;

/// The features that need the title's scripts.
pub trait GameActions: Send {
    /// `Err` with why the feature cannot work now.
    fn available(&self, id: Id) -> Result<(), String>;
    /// Its value now (a toggle's state, a number).
    fn value(&self, id: Id) -> Value;
    /// Does it: `Ok` with an optional line for the menu.
    fn apply(&mut self, id: Id, value: Value) -> Result<Option<String>, String>;
}

/// The reason given for a script feature the game actions do not have.
pub const NOT_YET: &str = "Not available yet: needs the title's script natives, which the runtime cannot call yet (docs/mod-menu.md).";

/// The reason given for every script feature when the game actions do not run in this process: they start with
/// the game, when the trainer is on then (`apps/leonida/src/game_actions.rs`, `install`).
pub const OFF_THIS_RUN: &str = "Not available in this run: the game actions start with the game when the trainer is on. If you just turned it on, restart the game.";

/// No script features.
pub struct NotYet;

impl GameActions for NotYet {
    fn available(&self, _: Id) -> Result<(), String> {
        Err(NOT_YET.into())
    }
    fn value(&self, _: Id) -> Value {
        Value::None
    }
    fn apply(&mut self, _: Id, _: Value) -> Result<Option<String>, String> {
        Err(NOT_YET.into())
    }
}

/// How long a teleport from the menu holds the player at its new place.
const HOLD_MS: u32 = 3000;
/// "Forward 10 m".
const HOP_M: f32 = 10.0;

/// The script features through [`NotYet`], and the teleports through the
/// runtime's player hook.
pub struct Player;

/// Where a Teleport item that keeps its place here goes: a position of the player's, or a place known by name.
fn place_of(id: Id) -> Result<[f32; 3], String> {
    let gone = "Nothing saved yet: use Save position first.";
    if id == "teleport.load" {
        return shelf::positions().last().map(|p| p.at).ok_or_else(|| gone.into());
    }
    if let Some(n) = id.strip_prefix("teleport.slot.") {
        return n.parse().ok().and_then(|n: usize| shelf::positions().get(n).map(|p| p.at)).ok_or_else(|| gone.into());
    }
    crate::places::find(id).map(|p| p.at).ok_or_else(|| "No such place.".into())
}

fn hook() -> Result<&'static knobs::PlayerHook, String> {
    knobs::player().ok_or_else(|| NO_PLAYER.to_string())
}

/// Whether the item `id` goes to a place kept here ([`place_of`]).
fn goes(id: Id) -> bool {
    id == "teleport.load" || id.starts_with("teleport.slot.") || id.starts_with("teleport.place.")
}

impl GameActions for Player {
    fn available(&self, id: Id) -> Result<(), String> {
        if let Some(answer) = knobs::hooks().find_map(|hook| (hook.available)(id)) {
            return answer;
        }
        match id {
            "teleport.save" | "teleport.save_as" | "teleport.forward" => (hook()?.ready)(),
            id if id.starts_with("teleport.forget.") => Ok(()),
            id if goes(id) => {
                (hook()?.ready)()?;
                place_of(id).map(|_| ())
            }
            "teleport.vice" => {
                let hook = hook()?;
                (hook.ready)()?;
                (hook.place)("vice").map(|_| ()).ok_or_else(|| {
                    "No Vice City position: set LEONIDA_VICE_CITY=x,y,z (docs/mod-menu.md).".into()
                })
            }
            _ if knobs::game().is_none() => Err(OFF_THIS_RUN.into()),
            _ => NotYet.available(id),
        }
    }

    fn value(&self, id: Id) -> Value {
        knobs::hooks().find_map(|hook| (hook.value)(id)).unwrap_or(Value::None)
    }

    fn apply(&mut self, id: Id, value: Value) -> Result<Option<String>, String> {
        self.available(id)?;
        if let Some(answer) = knobs::hooks().find_map(|hook| (hook.apply)(id, value)) {
            return answer;
        }
        if let Some(n) = id.strip_prefix("teleport.forget.") {
            let name = shelf::forget_position(n.parse().map_err(|_| "No such position.")?)?;
            return Ok(Some(format!("Deleted {name}.")));
        }
        let hook = hook()?;
        match id {
            "teleport.save" | "teleport.save_as" => {
                let here = (hook.position)()?;
                let name = if id == "teleport.save" { String::new() } else { shelf::typed_name() };
                shelf::keep_position(&name, here).map(|name| Some(format!("Saved {name}.")))
            }
            id if goes(id) => (hook.teleport)(place_of(id)?, HOLD_MS).map(Some),
            "teleport.forward" => {
                let here = (hook.position)()?;
                let [hx, hy] = (hook.heading)().ok_or("The player's heading is not known.")?;
                let to = [here[0] + hx * HOP_M, here[1] + hy * HOP_M, here[2]];
                (hook.teleport)(to, HOLD_MS / 3).map(Some)
            }
            "teleport.vice" => {
                let to = (hook.place)("vice").ok_or("No Vice City position.")?;
                (hook.teleport)(to, HOLD_MS * 2).map(Some)
            }
            _ => NotYet.apply(id, value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game hook that owns the wanted level and nothing else.
    fn available(id: &str) -> Option<Result<(), String>> {
        (id == "player.wanted").then_some(Ok(()))
    }
    fn value(id: &str) -> Option<Value> {
        (id == "player.wanted").then_some(Value::Number(2.0))
    }
    fn apply(id: &str, value: Value) -> Option<Result<Option<String>, String>> {
        (id == "player.wanted").then(|| Ok(Some(format!("asked for {value:?}"))))
    }

    #[test]
    fn the_game_hook_answers_its_items_and_the_rest_say_why_not() {
        let _one = knobs::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Without a hook every script feature says why it is not there: the
        // game actions are not running in this run.
        let mut player = Player;
        if knobs::game().is_none() {
            assert_eq!(player.available("player.wanted"), Err(OFF_THIS_RUN.into()));
            assert_eq!(
                player.available("teleport.waypoint"),
                Err(OFF_THIS_RUN.into())
            );
            assert_eq!(
                player.apply("teleport.waypoint", Value::None),
                Err(OFF_THIS_RUN.into())
            );
            assert_eq!(player.value("player.wanted"), Value::None);
            // A session's own page works all the same once the runtime lends what it asks, and the rest says why not.
            let ours = |id: &str| id == "together.bring";
            assert_eq!(player.available("together.bring"), Err(OFF_THIS_RUN.into()));
            knobs::provide_session(knobs::GameHook {
                available: |id| (id == "together.bring").then_some(Ok(())),
                value: |id| (id == "together.bring").then_some(Value::Bool(true)),
                apply: |id, _| (id == "together.bring").then(|| Ok(Some("sent".into()))),
            });
            for id in ["together.bring", "player.wanted"] {
                assert_eq!(player.available(id).is_ok(), ours(id), "{id}");
                assert_eq!(player.apply(id, Value::None), if ours(id) { Ok(Some("sent".into())) } else { Err(OFF_THIS_RUN.into()) });
            }
            assert_eq!(player.value("together.bring"), Value::Bool(true));
        }
        knobs::provide_game(knobs::GameHook {
            available,
            value,
            apply,
        });
        assert_eq!(player.available("player.wanted"), Ok(()));
        assert_eq!(player.value("player.wanted"), Value::Number(2.0));
        assert_eq!(
            player.apply("player.wanted", Value::Number(3.0)),
            Ok(Some("asked for Number(3.0)".into()))
        );
        // What the hook does not own goes on as before.
        assert_eq!(player.available("player.god"), Err(NOT_YET.into()));
        assert_eq!(player.value("player.god"), Value::None);
        assert!(player.apply("player.god", Value::Bool(true)).is_err());
        assert!(player.available("teleport.save").is_err() || knobs::player().is_some());
    }
}
