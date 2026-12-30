//! Leonida's pages, grouped as classic single-player trainers group them,
//! and the backend behind them: the menu's own size, [`GameActions`] for what
//! needs the title's scripts.

use crate::actions::GameActions;
use crate::knobs;
use crate::model::{Backend, Id, Item, Kind, Page, Value};
use crate::{places, shelf, together};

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
/// The vehicles found by name: its items are [`search`]'s answer for what is typed.
const SEARCH: usize = MENU + 1;
/// The title's own nine vehicle cheats, under the categories.
const QUICK: usize = SEARCH + 1;
const WORLD: usize = QUICK + 1;
/// One weapon at a time (`crate::weapons`).
const ARMOURY: usize = WORLD + 1;
/// Taking a model's looks: the page, its search and its models (`crate::peds`).
const SKIN: usize = ARMOURY + 1;
const SKIN_SEARCH: usize = SKIN + 1;
/// Spawning people and animals: the same.
const PEDS: usize = SKIN_SEARCH + 1;
const PEDS_SEARCH: usize = PEDS + 1;
/// What the player keeps (`crate::shelf`): the favourites and the last spawned, the positions, their names typed, the
/// same positions to delete; the places known by name (`crate::places`), and every item of the menu by its name.
const FAVOURITES: usize = PEDS_SEARCH + 1;
const SAVED: usize = FAVOURITES + 1;
const SAVE_AS: usize = SAVED + 1;
const FORGET: usize = SAVE_AS + 1;
const PLACES: usize = FORGET + 1;
const SEARCH_ALL: usize = PLACES + 1;
/// What the players of a session do with each other (`crate::together`).
const TOGETHER: usize = SEARCH_ALL + 1;
const TOGETHER_GO_TO: usize = TOGETHER + 1;
const TOGETHER_GIVE: usize = TOGETHER_GO_TO + 1;
const TOGETHER_EFFECTS: usize = TOGETHER_GIVE + 1;
const SKIN_MODELS: usize = TOGETHER_EFFECTS + 1;
const PEDS_MODELS: usize = SKIN_MODELS + crate::peds::PAGES;
/// The first of the vehicle pages (`crate::vehicles`): a category's, then its groups'.
const VEHICLES: usize = PEDS_MODELS + crate::peds::PAGES;

/// The Lua mods' page, when the mods run (`crate::mods`): the first page
/// after Leonida's own, and the mods' pages follow it.
pub const MODS: usize = VEHICLES + crate::vehicles::PAGES;

/// The weather types offered by name, in the order of the app's `WEATHER_NAMES`; "Weather number" reaches
/// every type the title has. "(ambient)" marks the title's `am_` variants, its region tags kept (AU, SU, W).
const WEATHERS: [&str; 33] = [
    "Sunny",
    "High pressure",
    "High pressure (ambient, SU)",
    "Clear (ambient)",
    "Mixed (ambient)",
    "Sunny (ambient, W)",
    "Fog",
    "Fog (ambient)",
    "Heavy rain (ambient)",
    "Thunder storm (ambient)",
    "Thunder storm (ambient, AU)",
    "Thick thunder (ambient, AU)",
    "Lightning (ambient, AU)",
    "Lightning (ambient, SU)",
    "Tropical storm (ambient)",
    "Tropical storm (ambient, AU)",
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
    "Very foggy (ambient)",
    "Clear (ambient, AU)",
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

const fn section(label: &'static str) -> Item {
    Item::new("", label, "", Kind::Section)
}

/// Whether the Appearance pages are shown. Not yet: the title's native for it (SET_PLAYER_MODEL) does nothing in build
/// 1.0.2.1, it queues a request that nothing reads.
const APPEARANCE: bool = false;

/// Whether an item belongs to the Appearance pages.
fn of_appearance(id: &str) -> bool {
    id.starts_with("skin.") || id == "go.skin" || id.starts_with("go.skin.")
}

const SKIN_HELP: &str = "Take these looks. On foot only; yours come back with Be yourself again.";
const SPAWN_HELP: &str = "Spawned in front of you.";

/// What a new NPC does, in the order of the app's `game_actions::peds`.
const BEHAVIOURS: [&str; 6] = ["Walks around", "Stays put", "Follows you", "Hands up", "Attacks you", "Cowers"];
/// Times of day by name: in the order of the app's `PRESETS`.
const DAYTIMES: [&str; 6] = ["Dawn", "Morning", "Noon", "Afternoon", "Dusk", "Night"];
/// How many NPCs are spawned at once: in the order of the same.
pub const COUNTS: [&str; 9] = ["1", "2", "3", "5", "10", "15", "20", "30", "50"];
/// How fast the world goes: in the order of the app's `game_actions::world`.
const SPEEDS: [&str; 4] = ["Normal", "75 %", "50 %", "25 %"];

/// The search pages and what finds their items.
pub const SEARCHES: [(usize, fn(&str) -> Vec<Item>); 5] = [
    (SEARCH, search),
    (SKIN_SEARCH, search_skins),
    (PEDS_SEARCH, search_peds),
    (SAVE_AS, save_as),
    (SEARCH_ALL, search_all),
];

/// The pages whose items are made as they open, what makes them, and what is said when there is none.
pub const LISTS: [(usize, fn() -> Vec<Item>, &str); 7] = [
    (
        FAVOURITES,
        || shelf::favourites(section("Last spawned")),
        "Nothing here yet: Insert or + (X on a pad) on any line of the menu puts it here.",
    ),
    (SAVED, || positions("teleport.slot.", "Go there."), "Nothing saved yet: use Save position first."),
    (FORGET, || positions("teleport.forget.", "Deletes it at once."), "Nothing saved yet: use Save position first."),
    (TOGETHER, || together::items(TOGETHER_PAGES), NOBODY),
    (TOGETHER_GO_TO, together::go_to_items, NOBODY),
    (TOGETHER_GIVE, together::give_items, NOBODY),
    (TOGETHER_EFFECTS, together::effect_items, NOBODY),
];

const NOBODY: &str = "Nobody else is here yet.";
const TOGETHER_PAGES: together::Pages =
    together::Pages { go_to: TOGETHER_GO_TO, give: TOGETHER_GIVE, effects: TOGETHER_EFFECTS };

/// The positions kept, the last saved first; an item's id is `id` and its position's number.
fn positions(id: &str, help: &'static str) -> Vec<Item> {
    let one = |(n, p): (usize, shelf::Position)| action(shelf::lasting(&format!("{id}{n}")), shelf::lasting(&p.name), help);
    shelf::positions().into_iter().enumerate().rev().map(one).collect()
}

/// What is typed is the name; the item saves.
fn save_as(typed: &str) -> Vec<Item> {
    shelf::type_name(typed);
    let save = action("teleport.save_as", "Save here under this name", "A position with this name already is moved here.");
    (!typed.trim().is_empty()).then_some(save).into_iter().collect()
}

/// The kinds of items the search through the whole menu tells apart: the start of their ids and their heading. The
/// menu's own items come before them, without one.
const FOUND: [(&str, &str); 5] = [
    ("spawn.v.", "Vehicles"),
    ("ped.m.", "NPCs"),
    ("weapons.give.", "Weapons"),
    ("teleport.place.", "Known places"),
    ("skin.m.", "Appearance"),
];

/// Every item whose label holds each word of `query`, in English or in the language shown; the menu's own are found
/// by their help too, after the others. Nothing for an empty query.
fn search_all(query: &str) -> Vec<Item> {
    static ALL: std::sync::OnceLock<Vec<Item>> = std::sync::OnceLock::new();
    let all = ALL.get_or_init(|| {
        let items = pages().into_iter().flat_map(|p| p.items);
        items.filter(|i| i.kind != Kind::Section && i.id != "go.search" && (APPEARANCE || !of_appearance(i.id))).collect()
    });
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let Some(first) = words.first() else { return Vec::new() };
    let mut groups: [Vec<(u8, String, &Item)>; FOUND.len() + 1] = Default::default();
    for item in all {
        let group = FOUND.iter().position(|(start, _)| item.id.starts_with(start)).map_or(0, |g| g + 1);
        let both = |text: &str| [text.to_lowercase(), crate::i18n_trainer::tr(text).to_lowercase()];
        let fits = |texts: &[String; 2]| texts.iter().any(|t| words.iter().all(|w| t.contains(w)));
        let label = both(item.label);
        let rank = if fits(&label) {
            u8::from(!label.iter().any(|l| l.split([' ', '\'', '-']).any(|w| w.starts_with(first))))
        } else if group == 0 && fits(&both(item.help)) {
            2
        } else {
            continue;
        };
        let [_, shown] = label;
        groups[group].push((rank, shown, item));
    }
    let mut found = Vec::new();
    for (g, mut items) in groups.into_iter().enumerate().filter(|(_, items)| !items.is_empty()) {
        items.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        found.extend(g.checked_sub(1).map(|g| section(FOUND[g].1)));
        found.extend(items.into_iter().map(|(.., item)| item.clone()));
    }
    found
}

fn search_skins(query: &str) -> Vec<Item> {
    crate::peds::search(query).into_iter().map(|p| action(p.skin, p.label, SKIN_HELP)).collect()
}

fn search_peds(query: &str) -> Vec<Item> {
    crate::peds::search(query).into_iter().map(|p| action(p.spawn, p.label, SPAWN_HELP)).collect()
}

/// The pages of the models from page `first` on, to take their looks (`skin`) or to spawn them, and the items that
/// open the categories.
fn ped_pages(pages: &mut [Page], first: usize, skin: bool) -> Vec<Item> {
    let list = |g: &crate::peds::Group| -> Vec<Item> {
        g.peds.iter().map(|p| if skin { action(p.skin, p.label, SKIN_HELP) } else { action(p.spawn, p.label, SPAWN_HELP) }).collect()
    };
    let mut next = first;
    let mut open = Vec::new();
    for c in crate::peds::CATEGORIES {
        let at = next;
        next += 1;
        open.push(page(if skin { c.skin } else { c.spawn }, c.title, c.help, at));
        let items = if let [only] = c.groups {
            list(only)
        } else {
            c.groups
                .iter()
                .map(|g| {
                    let to = next;
                    next += 1;
                    pages[to] = Page { title: g.title, items: list(g) };
                    page(if skin { g.skin } else { g.spawn }, g.title, c.help, to)
                })
                .collect()
        };
        pages[at] = Page { title: c.title, items };
    }
    debug_assert_eq!(next, first + crate::peds::PAGES);
    open
}

/// The search page's items for `query` ([`SEARCH`]): the vehicles found, spawned as from their own page.
fn search(query: &str) -> Vec<Item> {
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
            page("go.player", "Player", "Health, police and abilities.", PLAYER),
            page("go.skin", "Appearance", "Take the looks of a character, a passer-by or an animal.", SKIN),
            page("go.peds", "NPCs", "Spawn people and animals near you, and act on those around.", PEDS),
            page("go.vehicle", "Vehicles", "Spawn, repair and tune vehicles.", VEHICLE),
            page("go.weapons", "Weapons", "Weapons and ammunition.", WEAPONS),
            page("go.teleport", "Teleport", "Move the player.", TELEPORT),
            page("go.world", "World", "The speed of time, empty streets and fires.", WORLD),
            page("go.weather", "Weather", "The weather.", WEATHER),
            page("go.time", "Time", "The time of day.", TIME),
            page("go.misc", "Misc", "Radio, camera and colour filters.", MISC),
            page("go.favourites", "Favourites", "The lines you put there with Insert or + (X on a pad), and what you spawned last.", FAVOURITES),
            page("go.search", "Search", "Type part of a name to find anything in this menu.", SEARCH_ALL),
            page("go.settings", "Settings", "The menu itself.", SETTINGS),
        ],
    };
    pages[PLAYER] = Page {
        title: "Player",
        items: vec![
            action("player.heal", "Heal and armour", "Full health and armour."),
            action("player.max_health", "Raise maximum health", "To 200, the game's limit, and heals you."),
            action("player.cash", "Money: 20 000 $", "Fills the cash you carry up to the game's cap (20 000 $)."),
            action("player.clean", "Clean blood and water", "Wash off blood and dry off."),
            action("player.extinguish", "Put out the fire on you", "If you are burning."),
            action("player.bring_second", "Bring the other character here", "Jason or Lucia, whichever you are not playing."),
            action("player.launch", "Launch upwards", "Throws you some 8 metres up. The fall can hurt."),
            section("Abilities"),
            toggle("player.god", "God mode", "The player takes no damage."),
            toggle("player.keep_health", "Health always full", "You take damage, and it heals at once."),
            toggle("player.stamina", "Unlimited stamina", "Run and swim without tiring."),
            toggle("player.breath", "Unlimited breath", "Stay underwater as long as you like."),
            toggle("player.ability", "Special ability always charged", "The special ability's meter stays full."),
            toggle("player.fast_run", "Fast run", "Run faster."),
            toggle("player.no_ragdoll", "No ragdoll", "The player does not fall over."),
            section("Police and people"),
            Item::new(
                "player.wanted",
                "Wanted level",
                "Set the wanted level.",
                Kind::Number { min: 0.0, max: 5.0, step: 1.0, decimals: 0, suffix: "" },
            ),
            action("player.clear_wanted", "Clear wanted level", "Lose the police at once."),
            toggle("player.never_wanted", "Never wanted", "The police never come after the player."),
            toggle("player.ignored", "Ignored by everyone", "People and police pay you no attention."),
            toggle("player.invisible", "Invisible", "Others cannot see the player."),
            section("Movement"),
            toggle(
                "player.fly",
                "Free flight",
                "Through walls, the way you look: move as you walk; Space, Ctrl and Shift (X, B and A on a pad) for up, down and faster. Takes your vehicle along.",
            ),
            toggle("player.super_jump", "Super jump", "Jumps some 8 metres high. The fall can hurt."),
            toggle("player.freeze", "Freeze position", "You stay where you are."),
            toggle("player.no_gravity", "No gravity", "You float."),
            toggle("player.no_collision", "No collision", "You go through walls and things."),
        ],
    };
    pages[MAIN].items.retain(|i| APPEARANCE || !of_appearance(i.id));
    if together::on() {
        let help = "Go to your friends, call them, give them things.";
        pages[MAIN].items.insert(0, page("go.together", "Together", help, TOGETHER));
    }
    pages[TOGETHER] = Page { title: "Together", items: Vec::new() };
    pages[TOGETHER_GO_TO] = Page { title: "Go to a player", items: Vec::new() };
    pages[TOGETHER_GIVE] = Page { title: "Give something", items: Vec::new() };
    pages[TOGETHER_EFFECTS] = Page { title: "Effects for everyone", items: Vec::new() };
    let mut skins = vec![
        page("go.skin.search", "Search by name", "Type part of a name to find it.", SKIN_SEARCH),
        action("skin.closest", "Copy the closest NPC", "Take the looks of the person or animal closest to you (15 m)."),
        action("skin.back", "Be yourself again", "Back to the looks you had before."),
        section("Choose a model"),
    ];
    skins.extend(ped_pages(&mut pages, SKIN_MODELS, true));
    pages[SKIN] = Page { title: "Appearance", items: skins };
    pages[SKIN_SEARCH] = Page { title: "Search", items: Vec::new() };
    let mut people = vec![
        page("go.ped.search", "Search by name", "Type part of a name to find it.", PEDS_SEARCH),
        action("ped.closest", "Duplicate the closest NPC", "Another of the person or animal closest to you (15 m)."),
        Item::new("ped.behaviour", "Behaviour", "What an NPC does once spawned.", Kind::Choice(&BEHAVIOURS)),
        Item::new("ped.count", "How many", "How many are spawned at once. 80 of yours at most.", Kind::Choice(&COUNTS)),
        toggle("ped.god", "Invincible", "The NPCs you spawn take no damage."),
        section("Spawn"),
    ];
    people.extend(ped_pages(&mut pages, PEDS_MODELS, false));
    people.extend([
        section("Around you"),
        toggle("ped.freeze", "Freeze nearby NPCs", "Those within 15 m stay where they are until you turn it off."),
        toggle("world.flee", "Everyone flees", "People run away from you."),
        action("ped.behave", "Give my NPCs this behaviour", "Those already there do what Behaviour says."),
        action("ped.remove", "Remove my NPCs", "Takes away those you spawned."),
    ]);
    pages[PEDS] = Page { title: "NPCs", items: people };
    pages[PEDS_SEARCH] = Page { title: "Search", items: Vec::new() };
    pages[WORLD] = Page {
        title: "World",
        items: vec![
            Item::new("world.speed", "Game speed", "Slow motion.", Kind::Choice(&SPEEDS)),
            toggle("world.pause", "Pause the world", "Everything stands still; the menu goes on."),
            section("Streets"),
            toggle(
                "world.empty",
                "Empty streets",
                "Clears people and traffic within 150 m, your NPCs and any vehicle you are not in too.",
            ),
            action("world.fires", "Put out fires", "Every fire within 50 m."),
            action("world.explosion", "Explosion ahead", "15 m in front of you."),
            toggle("world.no_cops", "No police patrols", "No police appear by chance; they still come when you are wanted."),
            toggle("world.no_trains", "No trains", "No more trains appear."),
            toggle("world.no_boats", "No boats", "No more boats appear."),
        ],
    };
    pages[VEHICLE] = Page {
        title: "Vehicles",
        items: vec![
            page("go.spawn", "Spawn vehicle", "Pick a kind of vehicle to spawn.", SPAWN),
            section("Current vehicle"),
            action("vehicle.repair", "Repair", "Fix the current vehicle."),
            action("vehicle.fix_tyres", "Fix tyres", "Mend the current vehicle's burst tyres."),
            action("vehicle.refuel", "Refuel", "Fill the current vehicle's tank."),
            action("vehicle.clean", "Clean", "Wash the current vehicle: dirt and marks (not worn paint)."),
            action("vehicle.flip", "Flip upright", "Put the current vehicle back on its wheels."),
            action("vehicle.launch", "Launch upwards", "Throws the current vehicle into the air."),
            action("vehicle.open_doors", "Open all doors", "Open every door, the bonnet and the boot."),
            action("vehicle.close_doors", "Close all doors", "Shut them all."),
            action("vehicle.push", "Full speed ahead", "Some 160 km/h at once, the way the vehicle points."),
            action("vehicle.stop", "Stop dead", "Stands still at once."),
            section("Options"),
            toggle("vehicle.god", "Indestructible", "The current vehicle takes no damage."),
            toggle("vehicle.auto_repair", "Repair automatically", "Fixed as soon as it is damaged."),
            toggle("vehicle.tyres", "Bulletproof tyres", "The current vehicle's tyres cannot burst."),
            toggle("vehicle.lights", "Unbreakable lights", "The current vehicle's lights cannot break."),
            toggle("vehicle.boost", "Speed boost", "Faster acceleration."),
            toggle("vehicle.burnout", "Burnout", "Holds the car in place: accelerate to spin the wheels."),
            toggle("vehicle.seatbelt", "Seatbelt", "Never thrown through the windscreen."),
            toggle("vehicle.hazards", "Hazard lights", "Both indicators flash."),
            toggle("vehicle.full_beam", "Full beam", "The headlights at their brightest."),
            toggle("vehicle.locked", "Doors locked", "Nobody can pull you out."),
            toggle("vehicle.no_gravity", "No gravity", "The vehicle floats once off the ground."),
            toggle("vehicle.invisible", "Invisible", "The vehicle is not seen."),
            section("Wreck it"),
            action("vehicle.burst_tyres", "Burst the tyres", "Every one of them."),
            action("vehicle.break_doors", "Tear the doors off", "Doors, bonnet and boot."),
            action("vehicle.explode", "Blow it up", "With you in it: turn God mode on first."),
            section("Details"),
            action(
                "vehicle.tracker",
                "Remove tracker",
                "Take the GPS tracker off the current vehicle (done by itself for a spawned one once you get in). Writes what it finds to the log.",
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
            page("go.spawn.search", "Search by name", "Type part of a vehicle's name to find it.", SEARCH),
            section("Categories"),
        ],
    };
    // Every vehicle by name, after the search: the categories; a category of several groups
    // lists them, else its vehicles.
    pages[SEARCH] = Page { title: "Search", items: Vec::new() };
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
        "go.spawn.quick",
        "Quick picks (game cheats)",
        "The title's own nine vehicle cheats, as before.",
        QUICK,
    ));
    let mut armoury = Vec::new();
    for (kind, weapons) in crate::weapons::KINDS {
        armoury.push(section(kind));
        armoury.extend(weapons.iter().map(|w| action(w.id, w.label, "Given with its ammunition, in place of one its size if you carry too many.")));
    }
    // The cursor opens a page on its first line: never a heading.
    armoury.remove(0);
    pages[ARMOURY] = Page { title: "Pick a weapon", items: armoury };
    pages[WEAPONS] = Page {
        title: "Weapons",
        items: vec![
            action("weapons.all", "Get all weapons", "As many as the game lets you carry, with ammunition."),
            page("go.weapons.one", "Pick a weapon", "Pick the weapon you want, by its name in the game.", ARMOURY),
            toggle("weapons.infinite_ammo", "Infinite ammo", "Ammunition never runs out."),
            toggle("weapons.no_reload", "No reload", "The clip never empties."),
            action("weapons.drop", "Drop this weapon", "Puts down the one in your hand."),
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
            Item::new("time.preset", "Time of day", "Pick a moment of the day.", Kind::Choice(&DAYTIMES)),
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
            action("weather.random", "Random weather", "The game picks another."),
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
            page("go.teleport.places", "Known places", "Where the story's missions start, by their names (spoilers).", PLACES),
            action("teleport.forward", "Forward 10 m", "A short hop forward."),
            action("teleport.second", "To the other character", "To Jason or Lucia, whichever you are not playing."),
            action(
                "teleport.vice",
                "To Vice City",
                "To the busiest streets of the city, held in place for a few seconds while the ground loads.",
            ),
            section("Your positions"),
            action("teleport.save", "Save position", "Remember where the player is."),
            page("go.teleport.save_as", "Save with a name", "Type the name on the keyboard.", SAVE_AS),
            action("teleport.load", "Last saved position", "Back to the remembered place."),
            page("go.teleport.saved", "Saved positions", "All those you saved, kept from one run to the next.", SAVED),
            page("go.teleport.forget", "Delete a position", "Pick the one to delete.", FORGET),
        ],
    };
    pages[PLACES] = Page {
        title: "Known places",
        items: places::PLACES.iter().map(|p| action(p.id, p.name, "Go there.")).collect(),
    };
    pages[FAVOURITES] = Page { title: "Favourites", items: Vec::new() };
    pages[SAVED] = Page { title: "Saved positions", items: Vec::new() };
    pages[SAVE_AS] = Page { title: "Name of the position", items: Vec::new() };
    pages[FORGET] = Page { title: "Delete a position", items: Vec::new() };
    pages[SEARCH_ALL] = Page { title: "Search", items: Vec::new() };
    pages[MISC] = Page {
        title: "Misc",
        items: vec![
            action("misc.radio_next", "Next radio station", "Skip to the next station."),
            toggle("misc.no_shake", "No camera shake", "The camera stays steady."),
            section("Colour filters"),
            action("misc.filter_off", "Off", "The game's own colours."),
            action("misc.filter_vice_neon", "Vice Neon", "A neon look."),
            action("misc.filter_miami_pink", "Miami Pink", "A pink look."),
            action("misc.filter_golden_hour", "Golden Hour", "Warm evening light."),
            action("misc.filter_synthwave", "Synthwave", "Purple and blue."),
            action("misc.filter_noir", "Noir", "Dark and colourless."),
            action("misc.filter_old_film", "Old Film", "Washed-out colours."),
            action("misc.filter_night_vision", "Night Vision", "Green night vision."),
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

/// The pages of the mods that ship with the runtime: shown in the Vehicles
/// page, after "Spawn vehicle", rather than under Mods.
const VEHICLE_MODS: [(&str, &str); 2] = [
    ("Autopilot", "The game's own driving AI drives your vehicle."),
    ("Speedometer", "A speed gauge, shown only while you are in a vehicle."),
];

fn with_mods(mut all: Vec<Page>, on: bool) -> Vec<Page> {
    if on {
        let mut mods = crate::mods::pages(MODS);
        let mut at = 1;
        for (title, help) in VEHICLE_MODS {
            let Some(n) = mods.iter().skip(1).position(|p| p.title == title) else {
                continue;
            };
            let to = MODS + 1 + n;
            all[VEHICLE].items.insert(
                at,
                Item::new(
                    crate::mods::intern(&format!("go.vehmod.{n}")),
                    title,
                    help,
                    Kind::Submenu(to),
                ),
            );
            at += 1;
            mods[0].items.retain(|item| item.kind != Kind::Submenu(to));
        }
        // Mods is on the main page while another mod has a page, or the player's folder has mods to load again.
        if !mods[0].items.is_empty() {
            all[MAIN].items.push(page(
                "go.mods",
                "Mods",
                "Pages the Lua mods add, and a reload of them.",
                MODS,
            ));
        }
        all.extend(mods);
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
                    "Mandy Trainer, Leonida {}.",
                    option_env!("LEONIDA_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
                )));
            }
            (id, value) if id.starts_with("mod.") => return crate::mods::apply(id, value),
            (id, value) if !id.starts_with("go.") => {
                let done = self.game.apply(id, value);
                if done.is_ok() && (id.starts_with("spawn.v.") || id.starts_with("ped.m.")) {
                    shelf::spawned(id);
                }
                return done;
            }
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

    fn favourite(&self, id: Id) -> bool {
        shelf::is_favourite(id)
    }

    fn flip_favourite(&mut self, id: Id) -> Result<String, String> {
        shelf::flip_favourite(id)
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
            // The search and list pages' items are found or made as they open.
            let search = SEARCHES.iter().any(|(at, _)| *at == i) || LISTS.iter().any(|(at, ..)| *at == i);
            assert!(!p.title.is_empty() && (search || !p.items.is_empty()), "{i} {}", p.title);
            // The cursor opens a page on its first line: never a heading.
            assert!(p.items.first().is_none_or(|i| i.kind != Kind::Section), "{}", p.title);
            for item in p.items.iter().filter(|i| i.kind != Kind::Section) {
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
                "Player", "NPCs", "Vehicles", "Weapons", "Teleport", "World", "Weather", "Time", "Misc", "Favourites", "Search", "Settings"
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
        crate::mods::set_folder(true);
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
        assert_eq!(m.view(&b).caption, "Mods");
        m.handle(Input::Down, &mut b);
        m.handle(Input::Select, &mut b);
        assert_eq!(m.view(&b).caption, "Mine");
        crate::mods::take_events();
        m.handle(Input::Select, &mut b);
        let events = crate::mods::take_events();
        assert_eq!(events.len(), 1);
        assert_eq!((events[0].page, events[0].item), (0, 0));
        crate::mods::set_pages(vec![]);
    }

    #[test]
    fn the_bundled_mods_pages_sit_in_vehicles_and_the_others_under_mods() {
        let _one = knobs::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mod_page = |title: &str| crate::mods::ModPage {
            title: title.into(),
            items: vec![crate::mods::ModItem {
                label: "On".into(),
                help: String::new(),
                kind: crate::mods::ModKind::Toggle(false),
            }],
        };
        let alone = pages()[VEHICLE].items.len();
        let submenus = |p: &Page| {
            let to = |i: &Item| if let Kind::Submenu(to) = i.kind { Some((i.label, to)) } else { None };
            p.items.iter().filter_map(to).collect::<Vec<_>>()
        };
        // In the order the mods loaded; Vehicles keeps its own order, after its first item.
        crate::mods::set_pages(vec![mod_page("Speedometer"), mod_page("Mine"), mod_page("Autopilot")]);
        let all = with_mods(pages(), true);
        assert_eq!(all[VEHICLE].items.len(), alone + 2);
        assert_eq!(all[VEHICLE].items[1].kind, Kind::Submenu(MODS + 3));
        assert_eq!(all[VEHICLE].items[2].kind, Kind::Submenu(MODS + 1));
        assert_eq!((all[MODS + 3].title, all[MODS + 1].title), ("Autopilot", "Speedometer"));
        assert_eq!(submenus(&all[MODS]), [("Mine", MODS + 2)]);
        assert!(all[MAIN].items.iter().any(|i| i.kind == Kind::Submenu(MODS)));
        // With no other mod's page and no mod in the folder, the main page has no Mods item.
        crate::mods::set_folder(false);
        crate::mods::set_pages(vec![mod_page("Autopilot"), mod_page("Speedometer")]);
        let all = with_mods(pages(), true);
        assert_eq!(all[VEHICLE].items.len(), alone + 2);
        assert!(all[MAIN].items.iter().all(|i| i.kind != Kind::Submenu(MODS)));
        // A mod in the player's folder, even with no page: Mods is there, with the reload.
        crate::mods::set_folder(true);
        let all = with_mods(pages(), true);
        assert_eq!(all[MODS].items.iter().map(|i| i.id).collect::<Vec<_>>(), [crate::mods::RELOAD_ID]);
        assert!(all[MAIN].items.iter().any(|i| i.kind == Kind::Submenu(MODS)));
        crate::mods::set_folder(false);
        crate::mods::set_pages(vec![]);
    }

    #[test]
    fn the_whole_menu_is_searched_its_own_items_first() {
        assert!(search_all("  ").is_empty());
        let labels = |q: &str| search_all(q).iter().map(|i| i.label).collect::<Vec<_>>();
        assert_eq!(labels("super jump"), ["Super jump"]);
        assert_eq!(labels("GOD")[0], "God mode");
        // A page is found too, and opens; its help finds an item after the labels.
        assert!(search_all("teleport").iter().any(|i| i.kind == Kind::Submenu(TELEPORT)));
        assert!(labels("blood").contains(&"Clean blood and water"));
        // What the title does not do is neither on the main page nor found.
        assert!(["lucia", "appearance", "looks"].iter().all(|q| search_all(q).iter().all(|i| !of_appearance(i.id))));
        // Each other kind is under its heading, never one left empty.
        let found = search_all("shark");
        assert!(found[0].kind == Kind::Section || found[0].id.starts_with("go."));
        for (i, item) in found.iter().enumerate().filter(|(_, i)| i.kind == Kind::Section) {
            assert!(found.get(i + 1).is_some_and(|next| next.kind != Kind::Section), "{}", item.label);
        }
        // Through the menu: the cursor starts on an item, not on the heading.
        let mut b = Leonida::new(Box::new(NotYet));
        let mut m = Menu::new(pages(), 11);
        for (page, find) in SEARCHES {
            m.add_search(page, find);
        }
        m.handle(Input::Toggle, &mut b);
        m.handle(Input::Up, &mut b); // Settings
        m.handle(Input::Up, &mut b); // Search
        m.handle(Input::Select, &mut b);
        for c in "SHARK".chars() {
            m.type_char(c);
        }
        assert!(m.selected().is_some_and(|i| i.kind != Kind::Section));
        // Into a page it finds and back: what was found is still there.
        for _ in 0..5 {
            m.handle(Input::Back, &mut b);
        }
        for c in "TELEPORT".chars() {
            m.type_char(c);
        }
        while !m.selected().is_some_and(|i| i.id == "go.teleport") {
            m.handle(Input::Down, &mut b);
        }
        m.handle(Input::Select, &mut b);
        assert_eq!(m.page().title, "Teleport");
        m.handle(Input::Back, &mut b);
        assert_eq!((m.query(), m.selected().map(|i| i.id)), ("TELEPORT", Some("go.teleport")));
    }

    #[test]
    fn a_position_is_named_listed_and_deleted_and_a_favourite_starred() {
        let mut b = Leonida::new(Box::new(crate::actions::Player));
        let mut m = Menu::new(pages(), 11);
        for (page, make, empty) in LISTS {
            m.add_list(page, make, empty);
        }
        shelf::keep_position("test only", [1.0, 2.0, 3.0]).unwrap();
        assert!(positions("teleport.slot.", "").iter().any(|i| i.label == "test only"));
        let at = shelf::positions().iter().position(|p| p.name == "test only").unwrap();
        assert!(b.set(shelf::lasting(&format!("teleport.forget.{at}")), Value::None).is_ok());
        assert!(!positions("teleport.slot.", "").iter().any(|i| i.label == "test only"));
        // The star shows on the line, and the favourites' page lists it.
        m.handle(Input::Toggle, &mut b);
        m.handle(Input::Select, &mut b); // Player, on its first line
        m.handle(Input::Favourite, &mut b);
        assert_eq!(m.view(&b).rows[0].icon, Some(crate::icons::STAR));
        m.handle(Input::Back, &mut b);
        for _ in 0..3 {
            m.handle(Input::Up, &mut b);
        }
        m.handle(Input::Select, &mut b);
        assert_eq!(m.view(&b).caption, "Favourites");
        assert_eq!(m.selected().map(|i| i.id), Some("player.heal"));
        m.handle(Input::Favourite, &mut b);
        assert!(m.selected().is_none_or(|i| i.id != "player.heal"));
    }

    #[test]
    fn script_features_say_why_they_are_not_there() {
        let mut b = Leonida::new(Box::new(NotYet));
        let mut m = Menu::new(pages(), 11);
        m.handle(Input::Toggle, &mut b);
        m.handle(Input::Select, &mut b); // Player
        let v = m.view(&b);
        assert_eq!(v.caption, "Player");
        assert!(!v.rows[0].enabled);
        assert!(v.footer_warns && v.footer.contains("natives"));
        m.handle(Input::Select, &mut b);
        assert!(m.view(&b).footer.starts_with("Not available yet"));
    }
}
