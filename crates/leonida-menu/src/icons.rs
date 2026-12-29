//! The signs before the trainer's items: characters of Segoe MDL2 Assets, the icon font installed with Windows 10
//! and 11 (nothing of it is shipped). Where the font is missing the rows go without. The kinds of vehicles have
//! signs of their own (`vehicle_signs`).

/// What the painter itself draws with the font: the keys named at the foot and the help's mark.
pub const ENTER: char = '\u{e751}';
pub const BACK: char = '\u{e750}';
pub const UP: char = '\u{e74a}';
pub const DOWN: char = '\u{e74b}';
pub const INFO: char = '\u{e946}';
pub const WARNING: char = '\u{e7ba}';
pub const SEARCH: char = '\u{e721}';
/// A favourite's, instead of its own.
pub const STAR: char = '\u{e735}';

/// The signs by the start of an item's id; the first that fits is taken.
const SIGNS: &[(&str, char)] = &[
    ("go.player", '\u{e77b}'),
    ("go.favourites", STAR),
    ("go.search", SEARCH),
    ("go.teleport.save_as", '\u{e8ac}'),
    ("go.teleport.forget", '\u{e74d}'),
    ("teleport.forget.", '\u{e74d}'),
    ("go.skin.search", SEARCH),
    ("go.ped.search", SEARCH),
    ("go.spawn.search", SEARCH),
    ("go.skin.main", '\u{e735}'),
    ("go.ped.main", '\u{e735}'),
    ("go.skin.story", '\u{e8f1}'),
    ("go.ped.story", '\u{e8f1}'),
    ("go.skin.animals", '\u{eb51}'),
    ("go.ped.animals", '\u{eb51}'),
    ("go.skin.", '\u{e77b}'),
    ("go.ped.", '\u{e77b}'),
    ("go.skin", '\u{e771}'),
    ("go.peds", '\u{e716}'),
    ("go.vehicle", '\u{e804}'),
    ("go.spawn.quick", '\u{e945}'),
    ("go.spawn", '\u{e710}'),
    ("go.weapons", '\u{e81d}'),
    ("go.teleport", '\u{e707}'),
    ("go.world", '\u{e909}'),
    ("go.weather", '\u{e753}'),
    ("go.time", '\u{e823}'),
    ("go.misc", '\u{e712}'),
    ("go.settings", '\u{e713}'),
    ("go.menu", '\u{e740}'),
    ("go.mods", '\u{ea86}'),
    ("player.heal", '\u{e95e}'),
    ("player.keep_health", '\u{e95e}'),
    ("player.extinguish", '\u{eb42}'),
    ("player.max_health", '\u{e710}'),
    ("player.cash", '\u{e8c7}'),
    ("player.clean", '\u{eb42}'),
    ("player.bring_second", '\u{e8fa}'),
    ("player.launch", '\u{e74a}'),
    ("player.god", '\u{ea18}'),
    ("player.stamina", '\u{e945}'),
    ("player.ability", '\u{e945}'),
    ("player.fast_run", '\u{e805}'),
    ("player.breath", '\u{eb42}'),
    ("player.wanted", '\u{e734}'),
    ("player.clear_wanted", '\u{e734}'),
    ("player.never_wanted", '\u{e733}'),
    ("player.ignored", '\u{e733}'),
    ("player.invisible", '\u{ed1a}'),
    ("player.fly", '\u{e709}'),
    ("player.super_jump", '\u{e74a}'),
    ("player.freeze", '\u{e718}'),
    ("player.", '\u{e7c3}'),
    ("skin.closest", '\u{e8c8}'),
    ("skin.back", '\u{e7a7}'),
    ("ped.closest", '\u{e8c8}'),
    ("ped.behaviour", '\u{e805}'),
    ("ped.count", '\u{e716}'),
    ("ped.god", '\u{ea18}'),
    ("ped.freeze", '\u{e718}'),
    ("ped.behave", '\u{e805}'),
    ("ped.remove", '\u{e74d}'),
    ("vehicle.spawn_inside", '\u{e73e}'),
    ("vehicle.repair", '\u{e90f}'),
    ("vehicle.fix_tyres", '\u{e90f}'),
    ("vehicle.refuel", '\u{eb42}'),
    ("vehicle.clean", '\u{eb42}'),
    ("vehicle.flip", '\u{e7ad}'),
    ("vehicle.launch", '\u{e74a}'),
    ("vehicle.open_doors", '\u{e785}'),
    ("vehicle.close_doors", '\u{e72e}'),
    ("vehicle.god", '\u{ea18}'),
    ("vehicle.tyres", '\u{ea18}'),
    ("vehicle.lights", '\u{ea18}'),
    ("vehicle.boost", '\u{e945}'),
    ("vehicle.burnout", '\u{e945}'),
    ("vehicle.auto_repair", '\u{e90f}'),
    ("vehicle.push", '\u{e72a}'),
    ("vehicle.stop", '\u{e71a}'),
    ("vehicle.full_beam", '\u{e793}'),
    ("vehicle.locked", '\u{e72e}'),
    ("vehicle.no_gravity", '\u{e74a}'),
    ("vehicle.invisible", '\u{ed1a}'),
    ("vehicle.burst_tyres", '\u{e7ba}'),
    ("vehicle.break_doors", '\u{e785}'),
    ("vehicle.explode", '\u{e945}'),
    ("vehicle.hazards", '\u{e7ba}'),
    ("vehicle.", '\u{e804}'),
    ("weapons.drop", '\u{e74b}'),
    ("weapons.", '\u{e81d}'),
    ("teleport.save", '\u{e74e}'),
    ("teleport.second", '\u{e77b}'),
    ("teleport.clear_waypoint", '\u{e77a}'),
    ("teleport.forward", '\u{e72a}'),
    ("teleport.", '\u{e707}'),
    ("world.pause", '\u{e769}'),
    ("world.speed", '\u{e916}'),
    ("world.empty", '\u{e804}'),
    ("world.flee", '\u{e805}'),
    ("world.explosion", '\u{e945}'),
    ("world.fires", '\u{eb42}'),
    ("weather.random", '\u{e8b1}'),
    ("weather.freeze", '\u{e718}'),
    ("weather.", '\u{e753}'),
    ("time.forward", '\u{e72a}'),
    ("time.back", '\u{e72b}'),
    ("time.paused", '\u{e769}'),
    ("time.system", '\u{e7f4}'),
    ("time.", '\u{e823}'),
    ("misc.radio", '\u{e893}'),
    ("misc.filter", '\u{e790}'),
    ("misc.no_shake", '\u{e7b3}'),
    ("menu.scale", '\u{e740}'),
    ("settings.about", INFO),
];

/// The sign of the item `id`; none for a person in a list, or a mod's item.
pub fn of(id: &str) -> Option<char> {
    crate::vehicle_signs::of(id).or_else(|| of_the_font(id))
}

fn of_the_font(id: &str) -> Option<char> {
    SIGNS.iter().find(|(start, _)| id.starts_with(start)).map(|(_, sign)| *sign)
}

/// Every character this file names, once, for the atlas.
pub fn all() -> Vec<char> {
    let mut all = vec![ENTER, BACK, UP, DOWN, INFO, WARNING, SEARCH, STAR];
    all.extend(SIGNS.iter().map(|(_, sign)| *sign));
    all.sort_unstable();
    all.dedup();
    all
}
