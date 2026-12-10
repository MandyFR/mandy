//! Leonida's pages, grouped as classic single-player trainers group them,
//! and the backend behind them: the menu's own size, [`GameActions`] for what
//! needs the title's scripts.

use crate::actions::GameActions;
use crate::knobs;
use crate::model::{Backend, Id, Item, Kind, Page, Value};

const MAIN: usize = 0;
const PLAYER: usize = 1;
const VEHICLE: usize = 2;
const SPAWN: usize = 3;
const WEAPONS: usize = 4;
const TIME: usize = 5;
const WEATHER: usize = 6;
const TELEPORT: usize = 7;
const MISC: usize = 8;
const SETTINGS: usize = 9;
const MENU: usize = 10;
/// Traffic, pedestrians, police, gravity.
const WORLD: usize = MENU + 1;
/// The vehicles found by name: its items are [`search`]'s answer for what is typed.
pub const SEARCH: usize = WORLD + 1;
/// The title's own nine vehicle cheats, under the categories.
const QUICK: usize = SEARCH + 1;
/// The first of the vehicle pages (`crate::vehicles`): a category's, then its groups'.
const VEHICLES: usize = QUICK + 1;

/// The Lua mods' page, when the mods run (`crate::mods`): the first page
/// after Leonida's own, and the mods' pages follow it.
pub const MODS: usize = VEHICLES + crate::vehicles::PAGES;

/// The weather types offered by name, in the order of the app's `WEATHER_NAMES`; "Weather number" reaches
/// every type the title has.
const WEATHERS: [&str; 33] = [
    "Sunny",
    "High pressure",
    "High pressure (SU)",
    "Clear",
    "Mixed",
    "Sunny (W)",
    "Fog",
    "Ambient fog",
    "Heavy rain",
    "Thunder storm",
    "Thunder storm (AU)",
    "Thick thunder (AU)",
    "Lightning (AU)",
    "Lightning (SU)",
    "Tropical storm",
    "Tropical storm (AU)",
    "Hurricane",
    "Misty",
    "Clouds",
    "Overcast",
    "Dark overcast",
    "Drizzle",
    "Rain",
    "Shower",
    "Thunder",
    "Thunderstorm",
    "Hail",
    "Sandstorm",
    "Sunny (ambient)",
    "Overcast (ambient)",
    "Very foggy",
    "Clear (AU)",
    "Hurricane (ambient)",
];

const fn toggle(id: Id, label: &'static str, help: &'static str) -> Item {
    Item::new(id, label, help, Kind::Toggle)
}
const fn action(id: Id, label: &'static str, help: &'static str) -> Item {
    Item::new(id, label, help, Kind::Action)
}
const fn page(id: Id, label: &'static str, help: &'static str, to: usize) -> Item {
    Item::new(id, label, help, Kind::Submenu(to))
}

/// The search page's items for `query` ([`SEARCH`]): the vehicles found, spawned as from their own page.
pub fn search(query: &str) -> Vec<Item> {
    crate::vehicles::search(query).into_iter().map(|(v, g)| action(v.id, v.label, g.help)).collect()
}

/// The pages; the first is the main menu.
pub fn pages() -> Vec<Page> {
    let mut pages = vec![
        Page {
            title: "",
            items: Vec::new()
        };
        MODS
    ];
    pages[MAIN] = Page {
        title: "Main menu",
        items: vec![
            page(
                "go.player",
                "Player",
                "Health, wanted level and abilities.",
                PLAYER,
            ),
            page(
                "go.vehicle",
                "Vehicle",
                "Spawn, repair and tune vehicles.",
                VEHICLE,
            ),
            page("go.weapons", "Weapons", "Weapons and ammunition.", WEAPONS),
            page("go.time", "Time", "The time of day.", TIME),
            page("go.weather", "Weather", "The weather.", WEATHER),
            page("go.world", "World", "Traffic, pedestrians, police and gravity.", WORLD),
            page("go.teleport", "Teleport", "Move the player.", TELEPORT),
            page("go.misc", "Misc", "The HUD and the mobile radio.", MISC),
            page("go.settings", "Settings", "The menu itself.", SETTINGS),
        ],
    };
    pages[PLAYER] = Page {
        title: "Player",
        items: vec![
            action("player.heal", "Heal and armour", "Full health and armour."),
            action(
                "player.clear_wanted",
                "Clear wanted level",
                "Lose the police at once.",
            ),
            Item::new(
                "player.wanted",
                "Wanted level",
                "Set the wanted level.",
                Kind::Number {
                    min: 0.0,
                    max: 5.0,
                    step: 1.0,
                    decimals: 0,
                    suffix: "",
                },
            ),
            action(
                "player.cash",
                "Money: 20 000 $",
                "Fills the cash you carry up to the game's cap (20 000 $).",
            ),
            action("player.clean", "Clean blood and water", "Wash off blood and dry off."),
            toggle("player.god", "God mode", "The player takes no damage."),
            toggle(
                "player.never_wanted",
                "Never wanted",
                "The police never come after the player.",
            ),
            toggle(
                "player.stamina",
                "Unlimited stamina",
                "Run and swim without tiring.",
            ),
            toggle("player.fast_run", "Fast run", "Run faster."),
            toggle("player.fast_swim", "Fast swim", "Swim faster."),
            toggle("player.super_jump", "Super jump", "Jump far higher."),
            toggle(
                "player.invisible",
                "Invisible",
                "Others cannot see the player.",
            ),
            toggle(
                "player.noiseless",
                "Noiseless",
                "The player makes no noise.",
            ),
            toggle(
                "player.no_ragdoll",
                "No ragdoll",
                "The player does not fall over.",
            ),
            toggle("player.ignored", "Ignored by everyone", "People and police pay you no attention."),
            toggle("player.freeze", "Freeze position", "You stay where you are."),
            toggle("player.no_gravity", "No gravity", "You float."),
            toggle("player.no_collision", "No collision", "You go through walls and things."),
            toggle("player.breath", "Unlimited breath", "Stay underwater as long as you like."),
            toggle("player.ability", "Special ability always charged", "The special ability's meter stays full."),
        ],
    };
    pages[VEHICLE] = Page {
        title: "Vehicle",
        items: vec![
            page(
                "go.spawn",
                "Spawn vehicle",
                "Pick a kind of vehicle to spawn.",
                SPAWN,
            ),
            action("vehicle.repair", "Repair", "Fix the current vehicle."),
            action(
                "vehicle.fix_tyres",
                "Fix tyres",
                "Mend the current vehicle's burst tyres.",
            ),
            action(
                "vehicle.clean",
                "Clean",
                "Wash the current vehicle: dirt and marks (not worn paint).",
            ),
            action(
                "vehicle.flip",
                "Flip upright",
                "Put the current vehicle back on its wheels.",
            ),
            action(
                "vehicle.paint",
                "Random paint",
                "A new colour for the current vehicle.",
            ),
            action("vehicle.open_doors", "Open all doors", "Open every door, the bonnet and the boot."),
            action("vehicle.close_doors", "Close all doors", "Shut them all."),
            toggle(
                "vehicle.god",
                "Indestructible",
                "The current vehicle takes no damage.",
            ),
            toggle(
                "vehicle.tyres",
                "Bulletproof tyres",
                "The current vehicle's tyres cannot burst.",
            ),
            toggle(
                "vehicle.lights",
                "Unbreakable lights",
                "The current vehicle's lights cannot break.",
            ),
            toggle("vehicle.boost", "Speed boost", "Faster acceleration."),
            toggle(
                "vehicle.seatbelt",
                "Seatbelt",
                "Never thrown through the windscreen.",
            ),
            toggle("vehicle.hazards", "Hazard lights", "Both indicators flash."),
            toggle("vehicle.alarm", "Alarm", "The car alarm is set."),
            action(
                "vehicle.tracker",
                "Remove tracker",
                "Take the GPS tracker off the current vehicle (done by itself for a spawned one once you get in). Writes what it finds to the log.",
            ),
            action(
                "vehicle.parts",
                "Vehicle parts",
                "Lists the items the current vehicle carries (its garage parts), as codes. Only reads.",
            ),
        ],
    };
    let quick = Page {
        title: "Quick picks",
        items: vec![
            action(
                "spawn.sports",
                "Sports car",
                "A sports car beside the player.",
            ),
            action("spawn.super", "Super car", "A super car beside the player."),
            action(
                "spawn.muscle",
                "Muscle car",
                "A muscle car beside the player.",
            ),
            action("spawn.suv", "SUV", "An SUV beside the player."),
            action(
                "spawn.offroad",
                "Off-road",
                "An off-road vehicle beside the player.",
            ),
            action(
                "spawn.bike",
                "Motorcycle",
                "A motorcycle beside the player.",
            ),
            action("spawn.boat", "Boat", "A boat, on water."),
            action(
                "spawn.heli",
                "Helicopter",
                "A helicopter beside the player.",
            ),
            action("spawn.plane", "Plane", "A small plane beside the player."),
        ],
    };
    pages[SPAWN] = Page {
        title: "Spawn vehicle",
        items: vec![
            toggle(
                "vehicle.spawn_inside",
                "Spawn inside",
                "On: you are put at the wheel of each vehicle you spawn.",
            ),
            page("spawn.search", "Search by name", "Type part of a vehicle's name to find it.", SEARCH),
        ],
    };
    // Every vehicle by name, after the search: the categories; a category of several groups
    // lists them, else its vehicles.
    pages.resize(MODS, Page { title: "", items: Vec::new() });
    pages[SEARCH] = Page { title: "Search by name", items: Vec::new() };
    pages[WORLD] = Page {
        title: "World",
        items: vec![
            toggle("world.no_traffic", "No traffic", "Empty roads."),
            toggle("world.no_peds", "No pedestrians", "Empty pavements."),
            toggle("world.no_police", "No random police", "No police patrols."),
            toggle("world.no_trains", "No trains", "No random trains."),
            toggle("world.no_boats", "No boats", "No random boats."),
            toggle("world.blackout", "Blackout", "City lights off."),
            toggle("world.moon_gravity", "Moon gravity", "Low gravity."),
        ],
    };
    pages[QUICK] = quick;
    let list = |g: &crate::vehicles::Group| -> Vec<Item> {
        g.vehicles.iter().map(|v| action(v.id, v.label, g.help)).collect()
    };
    let mut next = VEHICLES;
    for c in crate::vehicles::CATEGORIES {
        let at = next;
        next += 1;
        pages[SPAWN].items.push(page(c.id, c.title, c.help, at));
        let items = if let [only] = c.groups {
            list(only)
        } else {
            c.groups
                .iter()
                .map(|g| {
                    let to = next;
                    next += 1;
                    pages[to] = Page { title: g.title, items: list(g) };
                    page(g.id, g.title, c.help, to)
                })
                .collect()
        };
        pages[at] = Page { title: c.title, items };
    }
    debug_assert_eq!(next, MODS);
    // The title's nine cheats last, in their own page.
    pages[SPAWN].items.push(page(
        "spawn.quick",
        "Quick picks (game cheats)",
        "The title's own nine vehicle cheats, as before.",
        QUICK,
    ));
    pages[WEAPONS] = Page {
        title: "Weapons",
        items: vec![
            action(
                "weapons.all",
                "Get all weapons",
                "Every weapon, with ammunition.",
            ),
            toggle(
                "weapons.infinite_ammo",
                "Infinite ammo",
                "Ammunition never runs out.",
            ),
            toggle("weapons.no_reload", "No reload", "The clip never empties."),
            toggle(
                "weapons.fire",
                "Fire ammo",
                "Bullets set what they hit alight.",
            ),
            toggle("weapons.explosive", "Explosive ammo", "Bullets explode."),
            toggle(
                "weapons.explosive_melee",
                "Explosive melee",
                "Punches explode.",
            ),
            action("weapons.remove", "Remove all weapons", "Empty hands."),
        ],
    };
    pages[TIME] = Page {
        title: "Time",
        items: vec![
            Item::new(
                "time.hour",
                "Hour",
                "Set the time of day.",
                Kind::Number {
                    min: 0.0,
                    max: 23.0,
                    step: 1.0,
                    decimals: 0,
                    suffix: ":00",
                },
            ),
            action("time.forward", "Hour forward", "One hour on."),
            action("time.back", "Hour back", "One hour back."),
            toggle(
                "time.paused",
                "Clock paused",
                "The time of day stands still.",
            ),
            toggle(
                "time.system",
                "Sync with system",
                "The time of day follows the PC's clock.",
            ),
        ],
    };
    pages[WEATHER] = Page {
        title: "Weather",
        items: vec![
            Item::new(
                "weather.type",
                "Weather",
                "Pick the weather.",
                Kind::Choice(&WEATHERS),
            ),
            toggle(
                "weather.freeze",
                "Freeze weather",
                "The weather does not change.",
            ),
            Item::new(
                "weather.index",
                "Other weather (number)",
                "Any of the game's weather types, by its number in the game's own list.",
                Kind::Number {
                    min: 0.0,
                    max: 255.0,
                    step: 1.0,
                    decimals: 0,
                    suffix: "",
                },
            ),
        ],
    };
    pages[TELEPORT] = Page {
        title: "Teleport",
        items: vec![
            action(
                "teleport.waypoint",
                "To waypoint",
                "To the waypoint set on the map.",
            ),
            action("teleport.clear_waypoint", "Remove waypoint", "Take the waypoint off the map."),
            action(
                "teleport.save",
                "Save position",
                "Remember where the player is.",
            ),
            action(
                "teleport.load",
                "Saved position",
                "Back to the remembered place.",
            ),
            action("teleport.forward", "Forward 10 m", "A short hop forward."),
            action(
                "teleport.vice",
                "To Vice City",
                "To the position in LEONIDA_VICE_CITY (x,y,z in metres), held in place for a few seconds while the ground loads.",
            ),
        ],
    };
    pages[MISC] = Page {
        title: "Misc",
        items: vec![
            toggle("misc.hide_hud", "Hide HUD", "No HUD or radar."),
            toggle(
                "misc.radio_off",
                "Mobile radio off",
                "No radio outside vehicles.",
            ),
            action("misc.radio_next", "Next radio station", "Skip to the next station."),
            action("misc.filter_off", "Colour filter: off", "The game's own colours."),
            action("misc.filter_vice_neon", "Colour filter: Vice Neon", "A neon look."),
            action("misc.filter_miami_pink", "Colour filter: Miami Pink", "A pink look."),
            action("misc.filter_golden_hour", "Colour filter: Golden Hour", "Warm evening light."),
            action("misc.filter_synthwave", "Colour filter: Synthwave", "Purple and blue."),
            action("misc.filter_noir", "Colour filter: Noir", "Dark and colourless."),
            action("misc.filter_old_film", "Colour filter: Old Film", "Washed-out colours."),
            action("misc.filter_night_vision", "Colour filter: Night Vision", "Green night vision."),
        ],
    };
    pages[SETTINGS] = Page {
        title: "Settings",
        items: vec![
            page("go.menu", "Menu", "The menu's size.", MENU),
            action("settings.about", "About", "What this menu is."),
        ],
    };
    pages[MENU] = Page {
        title: "Menu",
        items: vec![Item::new(
            "menu.scale",
            "Menu size",
            "The menu's size against the picture's height.",
            Kind::Number {
                min: 0.6,
                max: 1.6,
                step: 0.05,
                decimals: 2,
                suffix: "x",
            },
        )],
    };
    pages
}

/// Leonida's pages and, while the Lua mods run, the Mods page and theirs
/// (a "Mods" item last on the main page).
pub fn pages_with_mods() -> Vec<Page> {
    with_mods(pages(), crate::mods::enabled())
}

fn with_mods(mut all: Vec<Page>, on: bool) -> Vec<Page> {
    if on {
        all[MAIN].items.push(page(
            "go.mods",
            "Mods",
            "Pages the Lua mods add, and a reload of them.",
            MODS,
        ));
        all.extend(crate::mods::pages(MODS));
    }
    all
}

/// The backend: runtime settings, else the game's scripts.
pub struct Leonida {
    pub game: Box<dyn GameActions>,
}

impl Leonida {
    pub fn new(game: Box<dyn GameActions>) -> Leonida {
        Leonida { game }
    }
}

impl Backend for Leonida {
    fn value(&self, id: Id) -> Value {
        match id {
            "menu.scale" => Value::Number(f64::from(knobs::MENU_SCALE.get())),
            id if id.starts_with("mod.") => crate::mods::value(id),
            id if id.starts_with("go.") || id == "settings.about" => Value::None,
            id => self.game.value(id),
        }
    }

    fn set(&mut self, id: Id, value: Value) -> Result<Option<String>, String> {
        match (id, value) {
            ("menu.scale", Value::Number(v)) => knobs::MENU_SCALE.set(v as f32),
            ("settings.about", _) => {
                return Ok(Some(format!(
                    "Leonida {} trainer menu. F4 opens and closes it; arrows or the number pad move, Enter or 5 selects, Backspace or 0 goes back. Single player only.",
                    env!("CARGO_PKG_VERSION")
                )));
            }
            (id, value) if id.starts_with("mod.") => return crate::mods::apply(id, value),
            (id, value) if !id.starts_with("go.") => return self.game.apply(id, value),
            _ => {}
        }
        Ok(None)
    }

    fn available(&self, id: Id) -> Result<(), String> {
        match id {
            id if id.starts_with("go.") => Ok(()),
            "menu.scale" | "settings.about" => Ok(()),
            id if id.starts_with("mod.") => Ok(()),
            id => self.game.available(id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::NotYet;
    use crate::model::{Input, Menu};

    #[test]
    fn every_submenu_points_at_a_page_and_ids_are_unique() {
        let pages = pages();
        let mut ids = std::collections::HashSet::new();
        for (i, p) in pages.iter().enumerate() {
            // The search page's items are found as one types.
            assert!(!p.title.is_empty() && (i == SEARCH || !p.items.is_empty()), "{}", p.title);
            for item in &p.items {
                assert!(ids.insert(item.id), "{} twice", item.id);
                if let Kind::Submenu(to) = item.kind {
                    assert!(to < pages.len() && to != 0);
                }
            }
        }
        let main: Vec<_> = pages[MAIN].items.iter().map(|i| i.label).collect();
        assert_eq!(
            main,
            [
                "Player", "Vehicle", "Weapons", "Time", "Weather", "World", "Teleport", "Misc", "Settings"
            ]
        );
    }

    #[test]
    fn the_mods_page_is_last_and_reachable_from_the_main_menu() {
        let _one = knobs::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::mods::set_pages(vec![crate::mods::ModPage {
            title: "Mine".into(),
            items: vec![crate::mods::ModItem {
                label: "Go".into(),
                help: String::new(),
                kind: crate::mods::ModKind::Action,
            }],
        }]);
        assert_eq!(with_mods(pages(), false).len(), MODS);
        let all = with_mods(pages(), true);
        assert_eq!(all.len(), MODS + 2);
        assert_eq!(all[MAIN].items.last().unwrap().kind, Kind::Submenu(MODS));
        assert_eq!(all[MODS].title, "Mods");
        assert_eq!(all[MODS + 1].title, "Mine");
        // Through the menu: Mods > Mine > Go reaches the mods' queue.
        let mut b = Leonida::new(Box::new(NotYet));
        let mut m = Menu::new(all, 11);
        m.handle(Input::Toggle, &mut b);
        m.handle(Input::Up, &mut b); // Mods, the last item
        m.handle(Input::Select, &mut b);
        assert_eq!(m.view(&b).caption, "MODS");
        m.handle(Input::Down, &mut b);
        m.handle(Input::Select, &mut b);
        assert_eq!(m.view(&b).caption, "MINE");
        crate::mods::take_events();
        m.handle(Input::Select, &mut b);
        let events = crate::mods::take_events();
        assert_eq!(events.len(), 1);
        assert_eq!((events[0].page, events[0].item), (0, 0));
        crate::mods::set_pages(vec![]);
    }

    #[test]
    fn script_features_say_why_they_are_not_there() {
        let mut b = Leonida::new(Box::new(NotYet));
        let mut m = Menu::new(pages(), 11);
        m.handle(Input::Toggle, &mut b);
        m.handle(Input::Select, &mut b); // Player
        let v = m.view(&b);
        assert_eq!(v.caption, "PLAYER");
        assert!(!v.rows[0].enabled);
        assert!(v.footer_warns && v.footer.contains("natives"));
        m.handle(Input::Select, &mut b);
        assert!(m.view(&b).footer.starts_with("Not available yet"));
    }
}
