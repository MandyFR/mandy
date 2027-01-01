//! Trainer items done by the title's script natives, called by their hashes ([`Game::native`]): the player's
//! visibility, ragdoll, stamina and run speed, the current vehicle (repair, wash, set upright, invincible, more
//! power, its parts, tyres, lights and tracker), the weapon in hand (no reload, ammunition kept full) and the
//! player's cash and wanted level.
//!
//! The hashes, argument cells and confidence levels are modpapi/scripthook-vi's native database for 1.0.2.1 (CC BY
//! 4.0; "GTA VI NativeDB from ScriptHook VI"); each entry below names its confidence. An entity is a reference of
//! two slots (as PLAYER_PED_ID gives it), a float one slot with its bits in the low half, a BOOL one slot.
//!
//! A toggle is set when the menu changes it and then kept up on the title's thread while it is on: the natives
//! named `..._THIS_FRAME`, and the move rate and power overrides, hold for one update only and are given at every
//! update; the rest are given again now and then, since a ped or a vehicle made anew (after a death, a switch of
//! character, another car) does not carry them. A toggle whose subject is missing (no vehicle) waits quietly.

use super::joaat;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use super::{Game, PLAYER_PED_ID, SET_ENTITY_COORDS, SET_ENTITY_INVINCIBLE, flight, log};

/// SET_ENTITY_VISIBLE (Entity, BOOL): corroborated.
const SET_ENTITY_VISIBLE: u64 = 0x37B2_7ED0_E86B_4B03;
/// SET_PED_CAN_RAGDOLL (Ped, BOOL): corroborated.
const SET_PED_CAN_RAGDOLL: u64 = 0xA95A_B1D5_4ED7_C88F;
/// _RESTORE_PED_STAMINA (Ped, float): a `guide` name, not checked against the binary by the database.
const RESTORE_PED_STAMINA: u64 = 0x7640_5DE0_98A9_7F2F;
/// SET_PED_MOVE_RATE_OVERRIDE (Ped, float): corroborated.
const SET_PED_MOVE_RATE_OVERRIDE: u64 = 0x5AF5_C62E_F7A4_07F0;
/// GET_VEHICLE_PED_IS_USING (Ped, BOOL) -> Vehicle: corroborated.
pub(super) const GET_VEHICLE_PED_IS_USING: u64 = 0xE5D1_5782_9F6B_52FE;
/// SET_VEHICLE_FIXED (Vehicle): corroborated.
const SET_VEHICLE_FIXED: u64 = 0x562E_51A9_867E_ED7D;
/// SET_VEHICLE_DIRT_LEVEL (Vehicle, float): corroborated.
const SET_VEHICLE_DIRT_LEVEL: u64 = 0x116E_A2F5_8A73_CB9F;
/// SET_VEHICLE_ON_GROUND_PROPERLY (Vehicle, BOOL, int, BOOL) -> BOOL: corroborated; what the last three do is not
/// known, they are given as 0.
const SET_VEHICLE_ON_GROUND_PROPERLY: u64 = 0xFE1F_80AD_8D9C_CCDA;
/// MODIFY_VEHICLE_TOP_SPEED (Vehicle, float, percent more): corroborated. After 3.5 s of full throttle a car did
/// 36.9 m/s at 100 and 22.8 at 0 in scripthook-vi's test, where SET_VEHICLE_CHEAT_POWER_INCREASE changed nothing.
const MODIFY_VEHICLE_TOP_SPEED: u64 = 0x8B35_3295_CA52_6C73;
/// SET_PED_INFINITE_AMMO_CLIP (Ped, BOOL): corroborated.
const SET_PED_INFINITE_AMMO_CLIP: u64 = 0x4943_58BE_0455_E1F9;
/// _REFILL_AMMO_IN_CURRENT_PED_WEAPON (Ped) -> BOOL: a `guide` name.
const REFILL_AMMO_IN_CURRENT_PED_WEAPON: u64 = 0x543F_AA0B_F5D5_4848;
/// _SET_DISABLE_PLAYER_WANTED_LEVEL (Ped player, BOOL disable), SET_POLICE_IGNORE_PLAYER (Ped player, BOOL),
/// SET_MAX_WANTED_LEVEL (int) and GET_MAX_WANTED_LEVEL () -> int. Together they keep the police away on 1.0.2.1
/// (seen in game: crimes gave no stars).
const SET_DISABLE_PLAYER_WANTED_LEVEL: u64 = 0xC6E0_04E4_798B_2EC7;
const SET_POLICE_IGNORE_PLAYER: u64 = 0x3CDC_5451_252F_7504;
const SET_MAX_WANTED_LEVEL: u64 = 0x11DC_91E6_D75B_42D3;
const GET_MAX_WANTED_LEVEL: u64 = 0x1D48_67B5_2FB3_052E;
/// The most stars the title allowed before Never wanted set it to 0 (-1: not read yet).
static MAX_WANTED_BEFORE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(-1);

/// The faster run's move rate, the vehicle's power with Speed boost, and the stamina given back.
const FAST_RUN_RATE: f32 = 1.45;
/// SET_VEHICLE_TYRES_CAN_BURST (Vehicle, BOOL).
const SET_VEHICLE_TYRES_CAN_BURST: u64 = 0xCAEF_901A_142F_5B16;
/// SET_VEHICLE_TYRE_FIXED (Vehicle, int tyre).
const SET_VEHICLE_TYRE_FIXED: u64 = 0xE96D_F8FD_94B9_3678;
/// How full the tank is (Vehicle, float 0 to 1). The title takes nothing else for the number, and does nothing for a vehicle without a tank.
const SET_VEHICLE_FUEL_SHARE: u64 = 0x27AF_2B2C_B362_AC7B;
/// SET_VEHICLE_HAS_UNBREAKABLE_LIGHTS (Vehicle, BOOL).
const SET_VEHICLE_HAS_UNBREAKABLE_LIGHTS: u64 = 0xFD75_FA0D_36FC_7AA1;
/// WASH_DECALS_FROM_VEHICLE (Vehicle, float) and REMOVE_DECALS_FROM_VEHICLE (Vehicle): marks, blood, mud.
const WASH_DECALS_FROM_VEHICLE: u64 = 0x4DBA_312A_4981_EA48;
const REMOVE_DECALS_FROM_VEHICLE: u64 = 0x28D1_EA2E_EAD3_4512;
/// The tyres a vehicle can have, as the studio's earlier games number them (0 to 5, then the trailers' 45 and 47).
const TYRES: [u64; 8] = [0, 1, 2, 3, 4, 5, 45, 47];
const BOOST_PERCENT: f32 = 100.0;
/// EXPLODE_VEHICLE (Vehicle, BOOL heard, BOOL unseen, Entity by whom).
const EXPLODE_VEHICLE: u64 = 0x13A8_9628_8A23_1261;
/// SET_VEHICLE_TYRE_BURST (Vehicle, int tyre, BOOL on the rim, float) and SET_VEHICLE_DOOR_BROKEN (Vehicle, int, BOOL).
const SET_VEHICLE_TYRE_BURST: u64 = 0x7EBE_F0D1_E7E8_8C8D;
const SET_VEHICLE_DOOR_BROKEN: u64 = 0x5E39_287F_6999_30DF;
/// SET_VEHICLE_FORWARD_SPEED (Vehicle, float, BOOL), SET_VEHICLE_GRAVITY and SET_VEHICLE_FULLBEAM
/// (Vehicle, BOOL).
pub(super) const SET_VEHICLE_FORWARD_SPEED: u64 = 0x60ED_0918_0606_D50B;
const SET_VEHICLE_GRAVITY: u64 = 0x588A_DBCC_60B3_3179;
const SET_VEHICLE_FULLBEAM: u64 = 0x9408_EC23_8C9C_66B2;
const SET_VEHICLE_DOORS_LOCKED: u64 = 0xF8A2_AA26_6908_7595;
const GET_VEHICLE_ENGINE_HEALTH: u64 = 0xBC4D_DF7E_6F24_0053;
const GET_VEHICLE_BODY_HEALTH: u64 = 0x81CC_3E91_BDEE_C47A;
/// GET_ENTITY_HEALTH (Entity) and GET_ENTITY_MAX_HEALTH (Entity, BOOL): verified-high.
const GET_ENTITY_HEALTH: u64 = 0x158C_3F08_7DC9_7878;
const GET_ENTITY_MAX_HEALTH: u64 = 0x92E8_F3C3_EA28_A89F;
/// STOP_ENTITY_FIRE (Entity, BOOL, BOOL); MAKE_PED_DROP_WEAPON (Ped, BOOL, int, BOOL, BOOL).
const STOP_ENTITY_FIRE: u64 = 0x3BF3_E167_7C6F_8AE2;
const MAKE_PED_DROP_WEAPON: u64 = 0x1AFD_2C98_310B_39A2;
/// ADD_EXPLOSION (Vector3, int kind, float scale, BOOL heard, BOOL unseen, float shake).
const ADD_EXPLOSION: u64 = 0x6256_DACF_8290_A709;
/// SET_CREATE_RANDOM_COPS, SET_RANDOM_TRAINS, SET_RANDOM_BOATS (BOOL) and SET_RANDOM_WEATHER_TYPE (BOOL, BOOL).
const SET_CREATE_RANDOM_COPS: u64 = 0xFDB2_AC92_EFD1_974D;
const SET_RANDOM_TRAINS: u64 = 0x817D_5675_EEA9_3911;
const SET_RANDOM_BOATS: u64 = 0xB1C9_2478_0BB2_BB92;
const SET_RANDOM_WEATHER_TYPE: u64 = 0x1354_C38D_91A5_8041;
// The natives below come from scripthook-vi's trainer (modpapi/scripthook-vi), in the forms it calls them.
/// SET_EVERYONE_IGNORE_PLAYER (Ped, BOOL).
const SET_EVERYONE_IGNORE_PLAYER: u64 = 0x76DA_47AD_CB9C_F589;
/// FREEZE_ENTITY_POSITION (Entity, BOOL).
pub(super) const FREEZE_ENTITY_POSITION: u64 = 0x294E_68AB_8261_0485;
/// SET_PED_GRAVITY (Ped, BOOL).
const SET_PED_GRAVITY: u64 = 0x4952_69F5_600B_B849;
/// SET_ENTITY_COLLISION (Entity, BOOL, BOOL, BOOL): checked by them in game (GET_ENTITY_COLLISION_DISABLED followed).
pub(super) const SET_ENTITY_COLLISION: u64 = 0xF6BA_C473_0990_7DF6;
/// SET_PED_MAX_TIME_UNDERWATER and SET_PED_MAX_TIME_IN_WATER (Ped, float seconds).
const SET_PED_MAX_TIME_UNDERWATER: u64 = 0xD726_1ADD_945B_D73A;
const SET_PED_MAX_TIME_IN_WATER: u64 = 0xF99D_EEC2_BC37_AE96;
/// VI_CHARGE_SPECIAL_ABILITY (Ped, int kind, float, BOOL, BOOL): with (0 and 1, 1.0, true, false) the meter filled
/// in their test.
const VI_CHARGE_SPECIAL_ABILITY: u64 = 0x8C63_A232_9E25_363C;
/// CLEAR_PED_BLOOD_DAMAGE and CLEAR_PED_WETNESS (Ped).
const CLEAR_PED_BLOOD_DAMAGE: u64 = 0x5A5B_A7E8_701D_D98A;
const CLEAR_PED_WETNESS: u64 = 0x255B_C181_638D_F889;
/// SET_VEHICLE_INDICATOR_LIGHTS (Vehicle, int side, BOOL).
pub(super) const SET_VEHICLE_INDICATOR_LIGHTS: u64 = 0x1561_A233_A564_614A;
/// SET_VEHICLE_DOOR_OPEN (Vehicle, int door, BOOL loose, BOOL at once) and SET_VEHICLE_DOORS_SHUT (Vehicle, BOOL).
const SET_VEHICLE_DOOR_OPEN: u64 = 0x5B98_DBED_AAF3_1C6D;
const SET_VEHICLE_DOORS_SHUT: u64 = 0xA4EE_0DA5_5B00_329B;
/// SET_WAYPOINT_OFF (): checked by them in game (IS_WAYPOINT_ACTIVE 1 -> 0).
const SET_WAYPOINT_OFF: u64 = 0xFDF2_CBC6_0573_BE17;
/// SKIP_RADIO_FORWARD (): the next radio station.
const SKIP_RADIO_FORWARD: u64 = 0x71D1_63DA_9224_4226;
/// SET_TRANSITION_TIMECYCLE_MODIFIER (int hash, float), SET_TIMECYCLE_MODIFIER_STRENGTH (float),
/// CLEAR_TIMECYCLE_MODIFIER () and ANIMPOSTFX_STOP_ALL (): the colour filters.
const SET_TRANSITION_TIMECYCLE_MODIFIER: u64 = 0x0B7E_27F3_006D_85F6;
const SET_TIMECYCLE_MODIFIER_STRENGTH: u64 = 0x3AB3_C0C8_0248_B363;
const CLEAR_TIMECYCLE_MODIFIER: u64 = 0x29CB_6E04_F1C0_B50D;
const ANIMPOSTFX_STOP_ALL: u64 = 0xB39B_02DE_99A9_F5F2;
/// The colour filters: menu item and the title's timecycle modifier (their names, scripthook-vi's).
const FILTERS: [(&str, &str); 7] = [
    ("misc.filter_vice_neon", "MISSION_Prolgue_intro19"),
    ("misc.filter_miami_pink", "TC_MOD_Volume_Test"),
    ("misc.filter_golden_hour", "MISSION_Prolgue_intro24"),
    ("misc.filter_synthwave", "MISSION_Prolgue_intro18"),
    ("misc.filter_noir", "Game_MeditationEndFail_Dark"),
    ("misc.filter_old_film", "Overlay_DroneDesat"),
    ("misc.filter_night_vision", "EquipmentNightVision_Dark"),
];
/// SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE (Ped, int state): corroborated; 1 is "never" in the studio's earlier games.
const SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE: u64 = 0xE4B8_83B7_859A_CA96;
/// STOP_GAMEPLAY_CAM_SHAKING (BOOL at once): corroborated.
const STOP_GAMEPLAY_CAM_SHAKING: u64 = 0x6F04_9A06_1F21_BC2D;
/// SET_ALL_RANDOM_PEDS_FLEE_THIS_FRAME (Ped, the player's): corroborated.
const SET_ALL_RANDOM_PEDS_FLEE: u64 = 0xD0E2_14F5_2A3E_6759;
/// SET_ENTITY_VELOCITY (Entity, Vector3 in metres a second): corroborated.
pub(super) const SET_ENTITY_VELOCITY: u64 = 0x9169_2E90_E366_4484;
/// SET_PED_MAX_HEALTH (Ped, int): corroborated; SET_ENTITY_HEALTH (Entity, int, Entity killer, BOOL, BOOL).
const SET_PED_MAX_HEALTH: u64 = 0xB0CB_E62C_0A09_C873;
const SET_ENTITY_HEALTH: u64 = 0x7420_54EA_53D8_9812;
/// VI_GET_SECONDARY_PLAYER_PED () -> Entity: the one of Jason and Lucia who is not played.
const GET_SECONDARY_PLAYER_PED: u64 = 0xDA47_D31E_9BE2_9968;
/// STOP_FIRE_IN_RANGE (Vector3, float radius): corroborated.
const STOP_FIRE_IN_RANGE: u64 = 0x42BD_E8F7_24C7_0DB8;
/// SET_PED_INTO_VEHICLE (Ped, Vehicle, int seat): corroborated; -1 is the driver's in the studio's earlier games.
const SET_PED_INTO_VEHICLE: u64 = 0x61E3_F9C2_08A4_F29D;
/// IS_WAYPOINT_ACTIVE () -> BOOL: corroborated. _GET_WAYPOINT_COORDS () -> Vector3: a `guide` name.
const IS_WAYPOINT_ACTIVE: u64 = 0x3954_A11B_DFD4_E440;
const GET_WAYPOINT_COORDS: u64 = 0x3C08_78C4_D64C_F2F8;
/// GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD (Vector3, Vector3* groundZ, Vector3* normal) -> BOOL: corroborated.
const GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD: u64 = 0x9CE6_1954_D5D6_3565;
/// How long after a spawn the player is still put into the vehicle it made (updates).
const ENTER_WAIT: u64 = 300;
/// The update until which the player is put into the next spawned vehicle read ("Spawn inside").
static ENTER_UNTIL: AtomicU64 = AtomicU64::new(0);
const STAMINA: f32 = 100.0;

/// How a toggle is kept up while on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Keep {
    /// Given at every update: the native holds for one only.
    EveryUpdate,
    /// Given again every so many updates.
    Every(u64),
}

/// A trainer toggle done by natives.
struct Toggle {
    id: &'static str,
    natives: &'static [u64],
    keep: Keep,
    /// Gives the title the toggle's state (`on`); `Err` with why it could not (no vehicle, ...).
    set: unsafe fn(&Game, bool) -> Result<(), String>,
}

/// A trainer action done by natives: once, when asked.
struct Action {
    id: &'static str,
    natives: &'static [u64],
    run: unsafe fn(&Game) -> Result<String, String>,
}

static TOGGLES: [Toggle; 34] = [
    Toggle {
        id: "player.fly",
        natives: &[
            PLAYER_PED_ID,
            GET_VEHICLE_PED_IS_USING,
            FREEZE_ENTITY_POSITION,
            SET_ENTITY_COLLISION,
            super::GET_ENTITY_COORDS,
            flight::GET_GAMEPLAY_CAM_COORD,
            flight::SET_ENTITY_COORDS_NO_OFFSET,
        ],
        keep: Keep::EveryUpdate,
        set: flight::fly,
    },
    Toggle {
        id: "player.super_jump",
        natives: &[PLAYER_PED_ID, flight::IS_PED_JUMPING, SET_ENTITY_VELOCITY],
        keep: Keep::EveryUpdate,
        set: flight::super_jump,
    },
    Toggle { id: "player.keep_health", natives: &[PLAYER_PED_ID, GET_ENTITY_HEALTH, GET_ENTITY_MAX_HEALTH, SET_ENTITY_HEALTH], keep: Keep::Every(20), set: keep_health },
    Toggle { id: "vehicle.auto_repair", natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, GET_VEHICLE_ENGINE_HEALTH, GET_VEHICLE_BODY_HEALTH, SET_VEHICLE_FIXED], keep: Keep::Every(60), set: auto_repair },
    Toggle { id: "vehicle.no_gravity", natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_VEHICLE_GRAVITY], keep: Keep::Every(30), set: vehicle_no_gravity },
    Toggle { id: "vehicle.invisible", natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_ENTITY_VISIBLE], keep: Keep::Every(60), set: vehicle_invisible },
    Toggle { id: "vehicle.full_beam", natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_VEHICLE_FULLBEAM], keep: Keep::Every(60), set: full_beam },
    Toggle { id: "vehicle.locked", natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_VEHICLE_DOORS_LOCKED], keep: Keep::Every(120), set: locked_doors },
    Toggle { id: "world.no_cops", natives: &[SET_CREATE_RANDOM_COPS], keep: Keep::Every(30), set: no_cops },
    Toggle { id: "world.no_trains", natives: &[SET_RANDOM_TRAINS], keep: Keep::Every(30), set: no_trains },
    Toggle { id: "world.no_boats", natives: &[SET_RANDOM_BOATS], keep: Keep::Every(30), set: no_boats },
    Toggle { id: "misc.no_shake", natives: &[STOP_GAMEPLAY_CAM_SHAKING], keep: Keep::EveryUpdate, set: no_shake },
    Toggle { id: "world.flee", natives: &[PLAYER_PED_ID, SET_ALL_RANDOM_PEDS_FLEE], keep: Keep::EveryUpdate, set: flee },
    Toggle {
        id: "vehicle.burnout",
        natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_ENTITY_VELOCITY],
        keep: Keep::EveryUpdate,
        set: burnout,
    },
    Toggle { id: "player.ignored", natives: &[PLAYER_PED_ID, SET_EVERYONE_IGNORE_PLAYER], keep: Keep::Every(60), set: ignored },
    Toggle { id: "player.freeze", natives: &[PLAYER_PED_ID, FREEZE_ENTITY_POSITION], keep: Keep::Every(60), set: freeze },
    Toggle { id: "player.no_gravity", natives: &[PLAYER_PED_ID, SET_PED_GRAVITY], keep: Keep::Every(30), set: no_gravity },
    Toggle { id: "player.no_collision", natives: &[PLAYER_PED_ID, SET_ENTITY_COLLISION], keep: Keep::Every(30), set: no_collision },
    Toggle {
        id: "player.breath",
        natives: &[PLAYER_PED_ID, SET_PED_MAX_TIME_UNDERWATER, SET_PED_MAX_TIME_IN_WATER],
        keep: Keep::Every(120),
        set: breath,
    },
    Toggle { id: "player.ability", natives: &[PLAYER_PED_ID, VI_CHARGE_SPECIAL_ABILITY], keep: Keep::Every(60), set: ability },
    Toggle {
        id: "vehicle.hazards",
        natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_VEHICLE_INDICATOR_LIGHTS],
        keep: Keep::Every(60),
        set: hazards,
    },
    Toggle {
        id: "vehicle.seatbelt",
        natives: &[PLAYER_PED_ID, SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE],
        keep: Keep::Every(60),
        set: seatbelt,
    },
    // Only remembered: the spawn looks at it ([`spawned`]).
    Toggle { id: "vehicle.spawn_inside", natives: &[PLAYER_PED_ID, SET_PED_INTO_VEHICLE], keep: Keep::Every(u64::MAX / 2), set: nothing },
    Toggle { id: "player.invisible", natives: &[PLAYER_PED_ID, SET_ENTITY_VISIBLE], keep: Keep::Every(60), set: invisible },
    Toggle { id: "player.no_ragdoll", natives: &[PLAYER_PED_ID, SET_PED_CAN_RAGDOLL], keep: Keep::Every(60), set: no_ragdoll },
    Toggle { id: "player.stamina", natives: &[PLAYER_PED_ID, RESTORE_PED_STAMINA], keep: Keep::Every(15), set: stamina },
    Toggle { id: "player.fast_run", natives: &[PLAYER_PED_ID, SET_PED_MOVE_RATE_OVERRIDE], keep: Keep::EveryUpdate, set: fast_run },
    Toggle {
        id: "vehicle.god",
        natives: &[
            PLAYER_PED_ID,
            GET_VEHICLE_PED_IS_USING,
            SET_ENTITY_INVINCIBLE,
        ],
        keep: Keep::Every(30),
        set: vehicle_god,
    },
    Toggle {
        id: "vehicle.boost",
        natives: &[
            PLAYER_PED_ID,
            GET_VEHICLE_PED_IS_USING,
            MODIFY_VEHICLE_TOP_SPEED,
        ],
        keep: Keep::EveryUpdate,
        set: boost,
    },
    Toggle {
        id: "vehicle.tyres",
        natives: &[
            PLAYER_PED_ID,
            GET_VEHICLE_PED_IS_USING,
            SET_VEHICLE_TYRES_CAN_BURST,
        ],
        keep: Keep::Every(60),
        set: tyres,
    },
    Toggle {
        id: "vehicle.lights",
        natives: &[
            PLAYER_PED_ID,
            GET_VEHICLE_PED_IS_USING,
            SET_VEHICLE_HAS_UNBREAKABLE_LIGHTS,
        ],
        keep: Keep::Every(60),
        set: lights,
    },
    Toggle {
        id: "weapons.no_reload",
        natives: &[PLAYER_PED_ID, SET_PED_INFINITE_AMMO_CLIP],
        keep: Keep::Every(60),
        set: no_reload,
    },
    Toggle {
        id: "weapons.infinite_ammo",
        natives: &[PLAYER_PED_ID, SET_PED_INFINITE_AMMO_CLIP],
        keep: Keep::Every(15),
        set: infinite_ammo,
    },
    Toggle {
        id: "player.never_wanted",
        natives: &[
            PLAYER_PED_ID,
            SET_DISABLE_PLAYER_WANTED_LEVEL,
            SET_POLICE_IGNORE_PLAYER,
            SET_MAX_WANTED_LEVEL,
            GET_MAX_WANTED_LEVEL,
        ],
        keep: Keep::Every(30),
        set: never_wanted,
    },
];

static ACTIONS: [Action; 37] = [
    Action { id: "player.extinguish", natives: &[PLAYER_PED_ID, STOP_ENTITY_FIRE], run: extinguish },
    Action { id: "weapons.drop", natives: &[PLAYER_PED_ID, MAKE_PED_DROP_WEAPON], run: drop_weapon },
    Action { id: "vehicle.explode", natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, EXPLODE_VEHICLE], run: explode },
    Action { id: "vehicle.burst_tyres", natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_VEHICLE_TYRE_BURST], run: burst_tyres },
    Action { id: "vehicle.break_doors", natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_VEHICLE_DOOR_BROKEN], run: break_doors },
    Action { id: "vehicle.push", natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_VEHICLE_FORWARD_SPEED], run: push },
    Action { id: "vehicle.stop", natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_VEHICLE_FORWARD_SPEED], run: stop },
    Action { id: "world.explosion", natives: &[PLAYER_PED_ID, ADD_EXPLOSION], run: explosion },
    Action { id: "weather.random", natives: &[SET_RANDOM_WEATHER_TYPE], run: random_weather },
    Action { id: "player.max_health", natives: &[PLAYER_PED_ID, SET_PED_MAX_HEALTH, SET_ENTITY_HEALTH], run: max_health },
    Action { id: "player.launch", natives: &[PLAYER_PED_ID, SET_ENTITY_COORDS], run: launch },
    Action {
        id: "player.bring_second",
        natives: &[PLAYER_PED_ID, GET_SECONDARY_PLAYER_PED, SET_ENTITY_COORDS],
        run: bring_second,
    },
    Action {
        id: "teleport.second",
        natives: &[PLAYER_PED_ID, GET_SECONDARY_PLAYER_PED, super::GET_ENTITY_COORDS, SET_ENTITY_COORDS],
        run: to_second,
    },
    Action {
        id: "vehicle.launch",
        natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_ENTITY_VELOCITY],
        run: launch_vehicle,
    },
    Action { id: "world.fires", natives: &[PLAYER_PED_ID, STOP_FIRE_IN_RANGE], run: fires_out },
    Action { id: "player.clean", natives: &[PLAYER_PED_ID, CLEAR_PED_BLOOD_DAMAGE, CLEAR_PED_WETNESS], run: clean_player },
    Action { id: "vehicle.open_doors", natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_VEHICLE_DOOR_OPEN], run: open_doors },
    Action { id: "vehicle.close_doors", natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_VEHICLE_DOORS_SHUT], run: close_doors },
    Action { id: "teleport.clear_waypoint", natives: &[SET_WAYPOINT_OFF], run: clear_waypoint },
    Action { id: "misc.radio_next", natives: &[SKIP_RADIO_FORWARD], run: radio_next },
    Action { id: "misc.filter_off", natives: &[CLEAR_TIMECYCLE_MODIFIER, ANIMPOSTFX_STOP_ALL], run: filter_off },
    Action { id: FILTERS[0].0, natives: FILTER_NATIVES, run: |g| unsafe { filter(g, 0) } },
    Action { id: FILTERS[1].0, natives: FILTER_NATIVES, run: |g| unsafe { filter(g, 1) } },
    Action { id: FILTERS[2].0, natives: FILTER_NATIVES, run: |g| unsafe { filter(g, 2) } },
    Action { id: FILTERS[3].0, natives: FILTER_NATIVES, run: |g| unsafe { filter(g, 3) } },
    Action { id: FILTERS[4].0, natives: FILTER_NATIVES, run: |g| unsafe { filter(g, 4) } },
    Action { id: FILTERS[5].0, natives: FILTER_NATIVES, run: |g| unsafe { filter(g, 5) } },
    Action { id: FILTERS[6].0, natives: FILTER_NATIVES, run: |g| unsafe { filter(g, 6) } },
    Action {
        id: "teleport.waypoint",
        natives: &[PLAYER_PED_ID, IS_WAYPOINT_ACTIVE, GET_WAYPOINT_COORDS, SET_ENTITY_COORDS],
        run: to_waypoint,
    },
    Action {
        id: "vehicle.tracker",
        natives: &[
            PLAYER_PED_ID,
            GET_VEHICLE_PED_IS_USING,
            TRACKER_QUERY,
            TRACKER_SET_A,
            TRACKER_SET_B,
        ],
        run: tracker,
    },
    Action {
        id: "vehicle.repair",
        natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_VEHICLE_FIXED],
        run: repair,
    },
    Action {
        id: "vehicle.fix_tyres",
        natives: &[
            PLAYER_PED_ID,
            GET_VEHICLE_PED_IS_USING,
            SET_VEHICLE_TYRE_FIXED,
        ],
        run: fix_tyres,
    },
    Action {
        id: "player.cash",
        // Whose pocket ([`played_pocket`]); the other character's model is only asked when the played one is
        // neither's.
        natives: &[PLAYER_PED_ID, super::peds::GET_ENTITY_MODEL],
        run: cash,
    },
    Action {
        id: "weapons.all",
        natives: &[],
        run: super::weapons::give_all,
    },
    Action { id: "vehicle.refuel", natives: &[PLAYER_PED_ID, GET_VEHICLE_PED_IS_USING, SET_VEHICLE_FUEL_SHARE], run: refuel },
    Action {
        id: "vehicle.clean",
        natives: &[
            PLAYER_PED_ID,
            GET_VEHICLE_PED_IS_USING,
            SET_VEHICLE_DIRT_LEVEL,
        ],
        run: clean,
    },
    Action {
        id: "vehicle.flip",
        natives: &[
            PLAYER_PED_ID,
            GET_VEHICLE_PED_IS_USING,
            SET_VEHICLE_ON_GROUND_PROPERLY,
        ],
        run: flip,
    },
];

const COUNT: usize = TOGGLES.len();

/// Per toggle (the table's order): on, changed since given, the update it was last given at,
/// and whether keeping it up failed (logged once until it works again).
static ON: [AtomicBool; COUNT] = [const { AtomicBool::new(false) }; COUNT];
static CHANGED: [AtomicBool; COUNT] = [const { AtomicBool::new(false) }; COUNT];
static AT: [AtomicU64; COUNT] = [const { AtomicU64::new(0) }; COUNT];
static FAILING: [AtomicBool; COUNT] = [const { AtomicBool::new(false) }; COUNT];
/// Per toggle: the vehicle a vehicle option last changed.
static TOUCHED: [Mutex<Option<[u64; 2]>>; COUNT] = [const { Mutex::new(None) }; COUNT];

/// For a vehicle option that stays on the vehicle: its native, how many times it is given (once per side for the
/// indicators) and the last argument that puts the vehicle back to normal.
fn vehicle_normal(id: &str) -> Option<(u64, u64, u64)> {
    Some(match id {
        "vehicle.god" => (SET_ENTITY_INVINCIBLE, 1, 0),
        "vehicle.invisible" => (SET_ENTITY_VISIBLE, 1, 1),
        "vehicle.locked" => (SET_VEHICLE_DOORS_LOCKED, 1, 1),
        "vehicle.no_gravity" => (SET_VEHICLE_GRAVITY, 1, 1),
        "vehicle.boost" => (MODIFY_VEHICLE_TOP_SPEED, 1, float(0.0)),
        "vehicle.tyres" => (SET_VEHICLE_TYRES_CAN_BURST, 1, 1),
        "vehicle.lights" => (SET_VEHICLE_HAS_UNBREAKABLE_LIGHTS, 1, 0),
        "vehicle.full_beam" => (SET_VEHICLE_FULLBEAM, 1, 0),
        "vehicle.hazards" => (SET_VEHICLE_INDICATOR_LIGHTS, 2, 0),
        _ => return None,
    })
}

/// Puts the vehicle the option `i` changed back to normal when it goes off or the player is in another one, and
/// remembers the one it is about to change. A vehicle that is gone is forgotten without a call.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn let_go(game: &Game, i: usize, id: &str, on: bool) {
    let Some((hash, times, normal)) = vehicle_normal(id) else { return };
    // SAFETY: forwarded from this function's contract.
    let now = unsafe { game.vehicle_ref() }.ok();
    let mut touched = TOUCHED[i].lock().unwrap_or_else(|e| e.into_inner());
    if let Some(was) = *touched
        && (!on || now.is_some_and(|car| car != was))
    {
        *touched = None;
        // The current one is put back by the toggle itself as it goes off.
        // SAFETY: as above.
        if now != Some(was) && unsafe { super::peds::entity_of(game, was) } != 0 {
            for n in 0..times {
                let side = (times > 1).then_some(n);
                let args: Vec<u64> = was.into_iter().chain(side).chain([normal]).collect();
                // SAFETY: as above; the arguments the toggle's own setter gives this native.
                if let Err(why) = unsafe { game.native(hash, &args) } {
                    log(&format!("{id}: the vehicle before not put back: {why}"));
                }
            }
        }
    }
    if on && now.is_some() {
        *touched = now;
    }
}

fn toggles() -> impl Iterator<Item = (usize, &'static Toggle)> {
    TOGGLES.iter().enumerate()
}

fn toggle(id: &str) -> Option<(usize, &'static Toggle)> {
    toggles().find(|(_, t)| t.id == id)
}

/// The index of the action `id`, for [`super::Request::Effect`].
pub(super) fn action_index(id: &str) -> Option<usize> {
    ACTIONS.iter().position(|a| a.id == id)
}

/// Whether the menu item `id` is done here, and if so whether it can be now.
pub(super) fn available(game: &Game, id: &str) -> Option<Result<(), String>> {
    let natives = toggle(id)
        .map(|(_, t)| t.natives)
        .or_else(|| ACTIONS.iter().find(|a| a.id == id).map(|a| a.natives))?;
    let needs_player = natives.contains(&PLAYER_PED_ID);
    // These read or write the title's memory at 1.0.2.1's places: not offered on another build.
    if matches!(id, "player.cash" | "weapons.all") && !known_build(game) {
        return Some(Err(
            "Not in this executable: the places it uses are 1.0.2.1's.".to_owned(),
        ));
    }
    Some(game.ready(&[], needs_player).and_then(|()| {
        natives
            .iter()
            .all(|&hash| game.natives.find(hash).is_some())
            .then_some(())
            .ok_or_else(|| {
                "Not in this executable: the title's natives for it were not found.".to_owned()
            })
    }))
}

/// A toggle's state as the menu last set it.
pub(super) fn value(id: &str) -> Option<bool> {
    toggle(id).map(|(i, _)| ON[i].load(Ordering::Relaxed))
}

/// The menu sets a toggle: given to the title at its next update.
pub(super) fn set(id: &str, on: bool) -> Option<String> {
    let (i, _) = toggle(id)?;
    if on && id == "vehicle.spawn_inside" {
        // The vehicle a spawn makes is read from now on, to put the player in it.
        super::SPAWNED.lock().unwrap_or_else(|e| e.into_inner()).wanted = true;
    }
    ON[i].store(on, Ordering::Relaxed);
    // Release: the title's thread that sees CHANGED (Acquire) sees this ON too.
    CHANGED[i].store(true, Ordering::Release);
    Some(if on { "On." } else { "Off." }.to_owned())
}

/// Whether there is something to give the title at this update.
pub(super) fn waits(frame: u64) -> bool {
    flight::waits() || RISING.try_lock().is_ok_and(|r| r.is_some()) || toggles().any(|(i, t)| CHANGED[i].load(Ordering::Relaxed) || due(i, t, frame))
}

fn due(i: usize, t: &Toggle, frame: u64) -> bool {
    ON[i].load(Ordering::Relaxed)
        && match t.keep {
            Keep::EveryUpdate => true,
            Keep::Every(n) => frame >= AT[i].load(Ordering::Relaxed) + n,
        }
}

/// Runs the action at `index` ([`action_index`]).
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn run(game: &Game, index: usize) -> Result<String, String> {
    let action = ACTIONS.get(index).ok_or("no such action")?;
    // SAFETY: forwarded from this function's contract.
    unsafe { (action.run)(game) }.map(|line| format!("{}: {line}", action.id))
}

/// Gives the title what changed and keeps up what is on.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn keep_up(game: &Game, frame: u64) {
    // SAFETY: forwarded from this function's contract.
    unsafe {
        flight::land(game);
        rise(game);
    }
    for (i, t) in toggles() {
        let changed = CHANGED[i].swap(false, Ordering::Acquire);
        if !changed && !due(i, t, frame) {
            continue;
        }
        let on = ON[i].load(Ordering::Relaxed);
        AT[i].store(frame, Ordering::Relaxed);
        // SAFETY: forwarded from this function's contract.
        unsafe { let_go(game, i, t.id, on) };
        // SAFETY: forwarded from this function's contract.
        match unsafe { (t.set)(game, on) } {
            Ok(()) => {
                if changed || FAILING[i].swap(false, Ordering::Relaxed) {
                    log(&format!(
                        "update {frame}: {} {}",
                        t.id,
                        if on { "on" } else { "off" }
                    ));
                }
            }
            Err(why) => {
                if changed || !FAILING[i].swap(true, Ordering::Relaxed) {
                    log(&format!(
                        "update {frame}: {} {}: {why}",
                        t.id,
                        if on { "on" } else { "off" }
                    ));
                }
            }
        }
    }
}

pub(super) fn float(v: f32) -> u64 {
    u64::from(v.to_bits())
}

impl Game {
    /// The player's ped as a script reference of two slots.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    pub(super) unsafe fn player_ref(&self) -> Result<[u64; 2], String> {
        // SAFETY: forwarded from this function's contract; PLAYER_PED_ID takes no arguments.
        let me = unsafe { self.native(PLAYER_PED_ID, &[]) }?;
        if me[0] == 0 {
            return Err("no player reference".into());
        }
        Ok([me[0], me[1]])
    }

    /// The vehicle the player is in (or using) as a reference of two slots.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    pub(super) unsafe fn vehicle_ref(&self) -> Result<[u64; 2], String> {
        // SAFETY: forwarded from this function's contract.
        let [p0, p1] = unsafe { self.player_ref() }?;
        // SAFETY: as above; GET_VEHICLE_PED_IS_USING with the ped's two slots and its flag.
        let car = unsafe { self.native(GET_VEHICLE_PED_IS_USING, &[p0, p1, 0]) }?;
        if car[0] == 0 {
            return Err("the player is not in a vehicle".into());
        }
        Ok([car[0], car[1]])
    }

    /// `hash` on the player's ped with `rest` after it.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call, with the arguments that native takes after a ped.
    pub(super) unsafe fn on_player(&self, hash: u64, rest: &[u64]) -> Result<(), String> {
        // SAFETY: forwarded from this function's contract.
        let [p0, p1] = unsafe { self.player_ref() }?;
        let args: Vec<u64> = [p0, p1].into_iter().chain(rest.iter().copied()).collect();
        // SAFETY: as above.
        unsafe { self.native(hash, &args) }.map(|_| ())
    }

    /// `hash` on the player's vehicle with `rest` after it.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call, with the arguments that native takes after a vehicle.
    unsafe fn on_vehicle(&self, hash: u64, rest: &[u64]) -> Result<(), String> {
        // SAFETY: forwarded from this function's contract.
        let [v0, v1] = unsafe { self.vehicle_ref() }?;
        let args: Vec<u64> = [v0, v1].into_iter().chain(rest.iter().copied()).collect();
        // SAFETY: as above.
        unsafe { self.native(hash, &args) }.map(|_| ())
    }
}

// The toggles and actions. Each runs on the title's thread, from the deferred call (their callers' contract).

unsafe fn invisible(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: SET_ENTITY_VISIBLE takes the ped and a BOOL.
    unsafe { game.on_player(SET_ENTITY_VISIBLE, &[u64::from(!on)]) }
}

unsafe fn no_ragdoll(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: SET_PED_CAN_RAGDOLL takes the ped and a BOOL.
    unsafe { game.on_player(SET_PED_CAN_RAGDOLL, &[u64::from(!on)]) }
}

unsafe fn stamina(game: &Game, on: bool) -> Result<(), String> {
    if !on {
        return Ok(());
    }
    // SAFETY: _RESTORE_PED_STAMINA takes the ped and a float.
    unsafe { game.on_player(RESTORE_PED_STAMINA, &[float(STAMINA)]) }
}

unsafe fn fast_run(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: SET_PED_MOVE_RATE_OVERRIDE takes the ped and a float; 1 is the ped's own rate.
    unsafe {
        game.on_player(
            SET_PED_MOVE_RATE_OVERRIDE,
            &[float(if on { FAST_RUN_RATE } else { 1.0 })],
        )
    }
}

unsafe fn ignored(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: SET_EVERYONE_IGNORE_PLAYER takes the ped and a BOOL.
    unsafe { game.on_player(SET_EVERYONE_IGNORE_PLAYER, &[u64::from(on)]) }
}

unsafe fn freeze(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: FREEZE_ENTITY_POSITION takes the ped and a BOOL.
    unsafe { game.on_player(FREEZE_ENTITY_POSITION, &[u64::from(on)]) }
}

unsafe fn no_gravity(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: SET_PED_GRAVITY takes the ped and a BOOL (gravity on).
    unsafe { game.on_player(SET_PED_GRAVITY, &[u64::from(!on)]) }
}

unsafe fn no_collision(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: SET_ENTITY_COLLISION takes the ped and three BOOLs (collision on, then two given false).
    unsafe { game.on_player(SET_ENTITY_COLLISION, &[u64::from(!on), 0, 0]) }
}

unsafe fn breath(game: &Game, on: bool) -> Result<(), String> {
    let seconds = float(if on { 100_000.0 } else { 30.0 });
    // SAFETY: both take the ped and a float.
    unsafe { game.on_player(SET_PED_MAX_TIME_UNDERWATER, &[seconds]) }?;
    // SAFETY: as above.
    unsafe { game.on_player(SET_PED_MAX_TIME_IN_WATER, &[seconds]) }
}

unsafe fn ability(game: &Game, on: bool) -> Result<(), String> {
    if !on {
        return Ok(());
    }
    for kind in 0..2 {
        // SAFETY: VI_CHARGE_SPECIAL_ABILITY takes the ped, an int, a float and two BOOLs.
        unsafe { game.on_player(VI_CHARGE_SPECIAL_ABILITY, &[kind, float(1.0), 1, 0]) }?;
    }
    Ok(())
}

unsafe fn hazards(game: &Game, on: bool) -> Result<(), String> {
    for side in 0..2 {
        // SAFETY: SET_VEHICLE_INDICATOR_LIGHTS takes the vehicle, an int (0 right, 1 left) and a BOOL.
        unsafe { game.on_vehicle(SET_VEHICLE_INDICATOR_LIGHTS, &[side, u64::from(on)]) }?;
    }
    Ok(())
}

unsafe fn clean_player(game: &Game) -> Result<String, String> {
    // SAFETY: both take the ped.
    unsafe { game.on_player(CLEAR_PED_BLOOD_DAMAGE, &[]) }?;
    // SAFETY: as above.
    unsafe { game.on_player(CLEAR_PED_WETNESS, &[]) }?;
    Ok("blood and water washed off".into())
}

unsafe fn open_doors(game: &Game) -> Result<String, String> {
    for door in 0..6 {
        // SAFETY: SET_VEHICLE_DOOR_OPEN takes the vehicle, an int and two BOOLs (not loose, at once).
        unsafe { game.on_vehicle(SET_VEHICLE_DOOR_OPEN, &[door, 0, 1]) }?;
    }
    Ok("doors open".into())
}

unsafe fn close_doors(game: &Game) -> Result<String, String> {
    // SAFETY: SET_VEHICLE_DOORS_SHUT takes the vehicle and a BOOL (at once).
    unsafe { game.on_vehicle(SET_VEHICLE_DOORS_SHUT, &[1]) }?;
    Ok("doors shut".into())
}

unsafe fn clear_waypoint(game: &Game) -> Result<String, String> {
    // SAFETY: SET_WAYPOINT_OFF takes nothing.
    unsafe { game.native(SET_WAYPOINT_OFF, &[]) }?;
    Ok("waypoint removed".into())
}

unsafe fn radio_next(game: &Game) -> Result<String, String> {
    // SAFETY: SKIP_RADIO_FORWARD takes nothing.
    unsafe { game.native(SKIP_RADIO_FORWARD, &[]) }?;
    Ok("next station".into())
}

const FILTER_NATIVES: &[u64] = &[SET_TRANSITION_TIMECYCLE_MODIFIER, SET_TIMECYCLE_MODIFIER_STRENGTH];

/// The colour filter `FILTERS[i]` at full strength.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn filter(game: &Game, i: usize) -> Result<String, String> {
    let (_, name) = FILTERS[i];
    // SAFETY: SET_TRANSITION_TIMECYCLE_MODIFIER takes the modifier's hash (an int) and a float (the blend time).
    unsafe { game.native(SET_TRANSITION_TIMECYCLE_MODIFIER, &[u64::from(joaat(name)), float(0.0)]) }?;
    // SAFETY: SET_TIMECYCLE_MODIFIER_STRENGTH takes a float.
    unsafe { game.native(SET_TIMECYCLE_MODIFIER_STRENGTH, &[float(1.0)]) }?;
    Ok(format!("colour filter {name}"))
}

unsafe fn filter_off(game: &Game) -> Result<String, String> {
    // SAFETY: both take nothing.
    unsafe { game.native(CLEAR_TIMECYCLE_MODIFIER, &[]) }?;
    // SAFETY: as above.
    unsafe { game.native(ANIMPOSTFX_STOP_ALL, &[]) }?;
    Ok("colour filter off".into())
}

unsafe fn seatbelt(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE takes the ped and an int (0: the title's own rule, 1: never).
    unsafe { game.on_player(SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE, &[u64::from(on)]) }
}

unsafe fn nothing(_: &Game, _: bool) -> Result<(), String> {
    Ok(())
}

/// With "Spawn inside" on: puts the player into the vehicle the last spawn made, once the title has it.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn enter_spawned(game: &Game, frame: u64) {
    let until = ENTER_UNTIL.load(Ordering::Relaxed);
    if until == 0 {
        return;
    }
    if frame > until {
        ENTER_UNTIL.store(0, Ordering::Relaxed);
        log(&format!("update {frame}: spawn inside: the spawned vehicle was not read in time"));
        return;
    }
    let car = {
        let spawned = super::SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
        if spawned.pending > 0 { None } else { spawned.reference }
    };
    let Some([v0, v1]) = car else { return };
    ENTER_UNTIL.store(0, Ordering::Relaxed);
    // SAFETY: SET_PED_INTO_VEHICLE takes the ped, the vehicle and a seat (-1: the driver's).
    let done = unsafe { game.on_player(SET_PED_INTO_VEHICLE, &[v0, v1, -1i64 as u64]) };
    log(&format!("update {frame}: spawn inside: {}", done.map_or_else(|why| why, |()| "the player set in the vehicle".into())));
}

/// The player's vehicle, or the player on foot, set at `to` by the title's own SET_ENTITY_COORDS.
pub(super) unsafe fn set_place(game: &Game, to: [f32; 3]) -> Result<(), String> {
    // SAFETY: forwarded from this function's contract.
    let [e0, e1] = match unsafe { game.vehicle_ref() } {
        Ok(car) => car,
        // SAFETY: as above.
        Err(_) => unsafe { game.player_ref() }?,
    };
    let [x, y, z] = to.map(f32::to_bits);
    // SAFETY: SET_ENTITY_COORDS with its nine slots, as the Teleport request gives them.
    unsafe { game.native(SET_ENTITY_COORDS, &[e0, e1, u64::from(x) | u64::from(y) << 32, u64::from(z), 0, 0, 0, 1, 0]) }
        .map(|_| ())
}

/// [`set_place`], or for a place across the map an arrival ([`flight::arrive`]), which goes there the title's own way: true then.
/// `seeks`: the height is not the ground's.
unsafe fn set_place_or_travel(game: &Game, to: [f32; 3], seeks: bool) -> Result<bool, String> {
    // SAFETY: forwarded from this function's contract.
    let from = unsafe { game.world_position() }.ok_or("no player")?;
    if flight::across(from, to) && flight::can_arrive(game) {
        flight::arrive(to, seeks);
        return Ok(true);
    }
    // SAFETY: as above.
    unsafe { set_place(game, to) }.map(|()| false)
}

/// A height read where a native wrote it: a float that looks like one (a world's height, not 0 or junk).
pub(super) fn height(bits: u64) -> Option<f32> {
    let z = f32::from_bits(bits as u32);
    (z.is_finite() && z.abs() > 1.0e-3 && z.abs() < 5000.0).then_some(z)
}

unsafe fn to_waypoint(game: &Game) -> Result<String, String> {
    // SAFETY: IS_WAYPOINT_ACTIVE takes nothing.
    if unsafe { game.native(IS_WAYPOINT_ACTIVE, &[]) }?[0] as u32 == 0 {
        return Err("no waypoint is set on the map".into());
    }
    // SAFETY: _GET_WAYPOINT_COORDS takes nothing and gives a vector (two slots).
    let out = unsafe { game.native(GET_WAYPOINT_COORDS, &[]) }?;
    let [x, y, z] = [out[0] as u32, (out[0] >> 32) as u32, out[1] as u32].map(f32::from_bits);
    if !(x.is_finite() && y.is_finite() && x.abs() < 1.0e6 && y.abs() < 1.0e6) || (x == 0.0 && y == 0.0) {
        return Err(format!("the waypoint's place does not read ({x}, {y})"));
    }
    // The ground there, where the title has it loaded: asked from high above. The native writes a height, or a
    // vector whose third slot is the height: both places are looked at.
    #[repr(C, align(16))]
    struct Slots([u64; 4]);
    let (mut ground, mut normal) = (Slots([0; 4]), Slots([0; 4]));
    let mut found = None;
    if game.natives.find(GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD).is_some() {
        let from = [u64::from(x.to_bits()) | u64::from(y.to_bits()) << 32, u64::from(1000.0f32.to_bits())];
        let (g, n) = (&raw mut ground.0 as u64, &raw mut normal.0 as u64);
        // SAFETY: the place's two slots, then two places of four slots each for what it writes.
        let hit = unsafe { game.native(GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD, &[from[0], from[1], g, n]) }?;
        if hit[0] as u32 != 0 {
            found = height(ground.0[2]).or_else(|| height(ground.0[0]));
        }
    }
    let to_z = found.map(|g| g + 1.0).or_else(|| height(u64::from(z.to_bits())).map(|z| z + 1.0));
    let Some(to_z) = to_z else {
        // No height known: the same height as now, as near the ground as can be said.
        // SAFETY: forwarded from this function's contract.
        let here = unsafe { game.world_position() }.ok_or("no player")?;
        if flight::can_arrive(game) {
            flight::arrive([x, y, here[2] + 1.0], true);
            return Ok(format!("to the waypoint ({x:.1}, {y:.1}), held there until its ground is loaded"));
        }
        // SAFETY: as above.
        unsafe { set_place(game, [x, y, here[2] + 1.0]) }?;
        return Ok(format!("at the waypoint ({x:.1}, {y:.1}), its ground not known yet: ask again once the place has loaded"));
    };
    // SAFETY: forwarded from this function's contract.
    if unsafe { set_place_or_travel(game, [x, y, to_z], found.is_none()) }? {
        return Ok(format!("to the waypoint ({x:.1}, {y:.1}, {to_z:.1}), held there until its ground is loaded"));
    }
    Ok(format!(
        "at the waypoint ({x:.1}, {y:.1}, {to_z:.1}){}",
        if found.is_some() { "" } else { "; the ground there is not loaded yet: ask again if the place is wrong" }
    ))
}

unsafe fn vehicle_god(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: SET_ENTITY_INVINCIBLE takes the vehicle and a BOOL.
    unsafe { game.on_vehicle(SET_ENTITY_INVINCIBLE, &[u64::from(on)]) }
}

unsafe fn boost(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: MODIFY_VEHICLE_TOP_SPEED takes the vehicle and a float; 0 is its own power.
    unsafe { game.on_vehicle(MODIFY_VEHICLE_TOP_SPEED, &[float(if on { BOOST_PERCENT } else { 0.0 })]) }
}

/// No reload and Infinite ammo both hold the clip: it stays infinite while either is on, so turning one off
/// does not take it from the other.
fn infinite_clip() -> u64 {
    u64::from(
        value("weapons.no_reload") == Some(true) || value("weapons.infinite_ammo") == Some(true),
    )
}

unsafe fn no_reload(game: &Game, _on: bool) -> Result<(), String> {
    // SAFETY: SET_PED_INFINITE_AMMO_CLIP takes the ped and a BOOL.
    unsafe { game.on_player(SET_PED_INFINITE_AMMO_CLIP, &[infinite_clip()]) }
}

unsafe fn infinite_ammo(game: &Game, on: bool) -> Result<(), String> {
    // The refill alone did nothing in the title (2026-12-02): its ammunition is kept elsewhere. A clip that never
    // empties never draws on the reserve, so the ammunition does not go down; the refill is still asked, when there.
    // SAFETY: SET_PED_INFINITE_AMMO_CLIP takes the ped and a BOOL.
    unsafe { game.on_player(SET_PED_INFINITE_AMMO_CLIP, &[infinite_clip()]) }?;
    if on
        && game
            .natives
            .find(REFILL_AMMO_IN_CURRENT_PED_WEAPON)
            .is_some()
    {
        // SAFETY: _REFILL_AMMO_IN_CURRENT_PED_WEAPON takes the ped.
        let _ = unsafe { game.on_player(REFILL_AMMO_IN_CURRENT_PED_WEAPON, &[]) };
    }
    Ok(())
}

/// The police never look for the player: the title's wanted level disabled for the player, the police told to ignore
/// them, the most stars allowed 0 (put back as it was when off), and stars already there cleared.
unsafe fn never_wanted(game: &Game, on: bool) -> Result<(), String> {
    if on && MAX_WANTED_BEFORE.load(Ordering::Relaxed) < 0 {
        // SAFETY: GET_MAX_WANTED_LEVEL takes no arguments.
        let max = unsafe { game.native(GET_MAX_WANTED_LEVEL, &[]) }?[0] as u32 as i32;
        MAX_WANTED_BEFORE.store(i64::from(max.clamp(1, 6)), Ordering::Relaxed);
    }
    // SAFETY: the player's two slots, then a BOOL.
    unsafe { game.on_player(SET_DISABLE_PLAYER_WANTED_LEVEL, &[u64::from(on)]) }?;
    // SAFETY: as above.
    unsafe { game.on_player(SET_POLICE_IGNORE_PLAYER, &[u64::from(on)]) }?;
    // Off before the most stars were ever read: they were not changed, so they are left as they are.
    let max = if on {
        Some(0)
    } else {
        u64::try_from(MAX_WANTED_BEFORE.swap(-1, Ordering::Relaxed)).ok()
    };
    if let Some(max) = max {
        // SAFETY: SET_MAX_WANTED_LEVEL takes an int.
        unsafe { game.native(SET_MAX_WANTED_LEVEL, &[max]) }?;
    }
    if on
        && game
            .natives
            .find(super::CLEAR_PLAYER_WANTED_LEVEL)
            .is_some()
    {
        // SAFETY: CLEAR_PLAYER_WANTED_LEVEL takes the player's two slots.
        unsafe { game.on_player(super::CLEAR_PLAYER_WANTED_LEVEL, &[]) }?;
    }
    Ok(())
}

/// Natives the title's scripts call with a vehicle and a tracker kind (`integrated_tracker`, `tracker`,
/// `advanced_tracker`, `military_tracker`, joaat): unnamed in nativedb. `_0x5F92584040AFFA8B` returns an int (has
/// it?), the two others are void (add / remove, which is which not known yet).
const TRACKER_QUERY: u64 = 0x5F92_5840_40AF_FA8B;
const TRACKER_SET_A: u64 = 0xBAF4_5734_DD93_7C4E;
const TRACKER_SET_B: u64 = 0xF8D9_720A_B963_3C40;

/// Remove tracker: the current vehicle's "tracker" slot (the query gave `advanced_tracker` for a spawned car), then each
/// unnamed setter given the slot's kind and 0 (empty), then the kind and the tracker it holds, asking again after
/// each and stopping at the first that changes the answer. Each step is logged.
unsafe fn tracker(game: &Game) -> Result<String, String> {
    // SAFETY: forwarded from this function's contract.
    let car = unsafe { game.vehicle_ref() }?;
    let slot = u64::from(joaat("tracker"));
    // SAFETY: as above; the vehicle's two slots, then an int.
    let ask =
        || unsafe { game.native(TRACKER_QUERY, &[car[0], car[1], slot]) }.map(|r| r[0] as u32);
    let before = ask()?;
    let mut line = format!("tracker slot holds {before:#010x}");
    if before == 0 {
        return Ok(line + " (none)");
    }
    let held = u64::from(before);
    let tries: [(u64, &[u64]); 6] = [
        (TRACKER_SET_B, &[slot, 0]),
        (TRACKER_SET_A, &[slot, 0]),
        (TRACKER_SET_B, &[held]),
        (TRACKER_SET_A, &[held]),
        (TRACKER_SET_B, &[0]),
        (TRACKER_SET_A, &[0]),
    ];
    for (setter, rest) in tries {
        let args: Vec<u64> = [car[0], car[1]]
            .into_iter()
            .chain(rest.iter().copied())
            .collect();
        // SAFETY: as above; each setter with the vehicle's two slots and ints after them.
        unsafe { game.native(setter, &args) }?;
        let after = ask()?;
        line += &format!("; {setter:#018x}{rest:x?} -> {after:#010x}");
        if after != before {
            break;
        }
    }
    Ok(line)
}

/// After a spawn: the update until which the next vehicle the player gets into has its tracker taken out (0: none),
/// and the vehicle the player was in at the spawn (never that one).
static TRACKER_AFTER_SPAWN: std::sync::Mutex<Option<(u64, Option<[u64; 2]>)>> =
    std::sync::Mutex::new(None);
/// How many updates a spawned vehicle is waited for (some minutes at the title's rates here), and how often.
const TRACKER_WAIT: u64 = 3_600;
const TRACKER_EVERY: u64 = 15;

/// A vehicle was spawned at `frame`: the next one the player gets into has its tracker taken out.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn spawned(game: &Game, frame: u64) {
    if value("vehicle.spawn_inside") == Some(true) {
        ENTER_UNTIL.store(frame + ENTER_WAIT, Ordering::Relaxed);
    }
    // The tracker natives' arguments are known on 1.0.2.1 only, as the explicit Remove tracker item's.
    if !known_build(game) {
        return;
    }
    // SAFETY: forwarded from this function's contract.
    let was_in = unsafe { game.vehicle_ref() }.ok();
    *TRACKER_AFTER_SPAWN
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some((frame + TRACKER_WAIT, was_in));
}

/// Takes the tracker out of the spawned vehicle once the player is in it (see [`spawned`]).
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn tracker_after_spawn(game: &Game, frame: u64) {
    let mut pending = TRACKER_AFTER_SPAWN
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let Some((until, was_in)) = *pending else {
        return;
    };
    if frame > until {
        *pending = None;
        log(&format!(
            "update {frame}: tracker after spawn: no new vehicle entered"
        ));
        return;
    }
    if !frame.is_multiple_of(TRACKER_EVERY) {
        return;
    }
    // SAFETY: forwarded from this function's contract.
    let Ok(car) = (unsafe { game.vehicle_ref() }) else {
        return;
    };
    if Some(car) == was_in {
        return;
    }
    *pending = None;
    drop(pending);
    // SAFETY: as above.
    match unsafe { tracker(game) } {
        Ok(line) => log(&format!("update {frame}: tracker after spawn: {line}")),
        Err(why) => log(&format!(
            "update {frame}: tracker after spawn failed: {why}"
        )),
    }
}

unsafe fn repair(game: &Game) -> Result<String, String> {
    // SAFETY: SET_VEHICLE_FIXED takes the vehicle.
    unsafe { game.on_vehicle(SET_VEHICLE_FIXED, &[]) }.map(|()| "the vehicle repaired".into())
}

unsafe fn clean(game: &Game) -> Result<String, String> {
    // SAFETY: SET_VEHICLE_DIRT_LEVEL takes the vehicle and a float.
    unsafe { game.on_vehicle(SET_VEHICLE_DIRT_LEVEL, &[float(0.0)]) }?;
    // The marks too, where this executable has the natives for them (not its paint's wear: no native for that).
    let mut marks = 0;
    if game.natives.find(WASH_DECALS_FROM_VEHICLE).is_some() {
        // SAFETY: WASH_DECALS_FROM_VEHICLE takes the vehicle and a float (1: all).
        marks += usize::from(
            unsafe { game.on_vehicle(WASH_DECALS_FROM_VEHICLE, &[float(1.0)]) }.is_ok(),
        );
    }
    if game.natives.find(REMOVE_DECALS_FROM_VEHICLE).is_some() {
        // SAFETY: REMOVE_DECALS_FROM_VEHICLE takes the vehicle.
        marks += usize::from(unsafe { game.on_vehicle(REMOVE_DECALS_FROM_VEHICLE, &[]) }.is_ok());
    }
    Ok(format!(
        "the vehicle washed ({marks} of 2 mark removals given)"
    ))
}

/// 1.0.2.1: where the title keeps its inventory manager (a pointer), which maps inventory ids to inventories.
/// The way to the cash carried below is fraustiz/fro-trainer's (`samples/trainer/trainer.hpp`, `trainer::cash`,
/// MIT licence), found from the title's balance native; rewritten here, not copied.
const CASH_MANAGER: usize = 0x0A92_2BD8;
/// 1.0.2.1: the inventories of the two characters' pockets (the co-op engine's `collect_cash_cap_inventories`
/// names them too; their banks are 0xC000_0006 and 0xC000_0007). Both share one item map: Lucia's cash is the
/// one filed under 0xC000_0002's tag, Jason's the one under 0xC000_0003's.
const LUCIA_POCKET: u32 = 0xC000_0002;
const JASON_POCKET: u32 = 0xC000_0003;
/// The two characters' models (`player_story000_00` and `_01`, as `leonida-menu`'s `peds.rs` has them).
const LUCIA_MODEL: u64 = 0x6b13_b6b4_3f95_9856;
const JASON_MODEL: u64 = 0xfbf1_dae4_1545_b75d;
/// The title's cap on cash carried.
const CASH_CAP: u32 = 20_000;

/// The pocket of the character played, and their name: by the played ped's model, or, when it is neither
/// character's (none seen yet: the menu's skins do nothing on 1.0.2.1), by the model of the character not played.
/// Jason's when neither tells, as before Lucia's was known.
fn pocket_of(played: Option<u64>, other: Option<u64>) -> (u32, &'static str) {
    match (played, other) {
        (Some(JASON_MODEL), _) => (JASON_POCKET, "Jason"),
        (Some(LUCIA_MODEL), _) | (_, Some(JASON_MODEL)) => (LUCIA_POCKET, "Lucia"),
        _ => (JASON_POCKET, "Jason"),
    }
}

/// The pocket of the character played now ([`pocket_of`]).
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn played_pocket(game: &Game) -> (u32, &'static str) {
    let model = |of: [u64; 2]| {
        // SAFETY: forwarded from this function's contract; GET_ENTITY_MODEL takes the ped's two slots.
        unsafe { game.native(super::peds::GET_ENTITY_MODEL, &of) }
            .ok()
            .map(|out| out[0])
    };
    // SAFETY: forwarded from this function's contract.
    let played = unsafe { game.player_ref() }.ok().and_then(model);
    let other = match played {
        Some(LUCIA_MODEL | JASON_MODEL) => None,
        // SAFETY: as above.
        _ => unsafe { second(game) }.ok().and_then(model),
    };
    pocket_of(played, other)
}

/// In a map of `count` groups of 16 control bytes then 16 slots of `slot` bytes (a control byte with its top bit
/// set is an empty slot), each slot's 64-bit value at `value_at`, with its first 32-bit word.
fn map_slots(groups: usize, count: u32, slot: usize, value_at: usize) -> Vec<(u32, usize)> {
    use crate::player::mem;
    let mut out = Vec::new();
    if groups < 0x1_0000 || count == 0 || count > 4096 {
        return out;
    }
    let size = 16 + 16 * slot;
    for i in 0..count as usize {
        let Some(g) = mem::read_vec(groups + i * size, size) else {
            break;
        };
        for s in (0..16).filter(|&s| g[s] & 0x80 == 0) {
            let at = 16 + s * slot;
            let key = u32::from_le_bytes([g[at], g[at + 1], g[at + 2], g[at + 3]]);
            let value = u64::from_le_bytes(
                g[at + value_at..at + value_at + 8]
                    .try_into()
                    .unwrap_or_default(),
            );
            out.push((key, value as usize));
        }
    }
    out
}

/// Where the cash the player carries is counted (a u32), found the way the title's balance native finds it: the
/// inventory manager's map (count +0x77C8, groups +0x77D0, slots of {u32 id, u64 inventory}) gives the player's
/// inventory `pocket` ([`pocket_of`]); its tag at +0x0C and its item map at +0x10 (count +0x60, groups +0x68, slots
/// of {16-byte id, u64 item}); an item's amount at +0x18, its parent at +0x30, its definition at +0x38 (name +0x08,
/// category +0x10), its place in its parent at +0x40. The item map is shared with another inventory that has cash
/// of its own: the pocket's is the "currency_cash" item filed, up its parents, under the one whose place is the
/// pocket's tag.
fn cash_amount_at(base: usize, pocket: u32) -> Option<usize> {
    use crate::player::mem;
    let word =
        |at: usize| mem::read_vec(at, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let ptr = |at: usize| {
        mem::read_u64(at)
            .map(|v| v as usize)
            .filter(|&v| v >= 0x1_0000)
    };
    let manager = ptr(base + CASH_MANAGER)?;
    let inventories = map_slots(ptr(manager + 0x77D0)?, word(manager + 0x77C8)?, 16, 8);
    let inventory = inventories
        .iter()
        .find(|&&(id, _)| id == pocket)
        .map(|&(_, at)| at)?;
    cash_amount_in(inventory)
}

/// The same in an inventory known already.
fn cash_amount_in(inventory: usize) -> Option<usize> {
    use crate::player::mem;
    let word =
        |at: usize| mem::read_vec(at, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let ptr = |at: usize| {
        mem::read_u64(at)
            .map(|v| v as usize)
            .filter(|&v| v >= 0x1_0000)
    };
    let tag = word(inventory + 0x0C)?;
    let items = ptr(inventory + 0x10)?;
    let (name, category) = (joaat("currency_cash"), joaat("currency"));
    map_slots(ptr(items + 0x68)?, word(items + 0x60)?, 24, 16)
        .into_iter()
        .find_map(|(_, item)| {
            let def = ptr(item + 0x38)?;
            if word(def + 0x08)? != name || word(def + 0x10)? != category {
                return None;
            }
            let mut at = item;
            for _ in 0..8 {
                let parent = ptr(at + 0x30)?;
                if word(parent + 0x40) == Some(tag) {
                    return Some(item + 0x18);
                }
                at = parent;
            }
            None
        })
}

/// Fills the cash the player carries up to the title's cap (20 000 $). Only that amount is written: writing
/// other copies too had broken purchases in fro-trainer's runs, the amount alone kept them working. A character who
/// carries none at all has no such amount: the title is asked for it ([`super::together::cash_for_player`]).
unsafe fn cash(game: &Game) -> Result<String, String> {
    // SAFETY: forwarded from this function's contract.
    unsafe {
        add_cash(game, CASH_CAP).or_else(|why| match super::together::cash_for_player(CASH_CAP) {
            Ok(line) => Ok(format!("{why}: {line}")),
            Err(also) => Err(format!("{why}, and {also}")),
        })
    }
}

/// Adds `dollars` to the cash the player carries, up to the title's cap; written as [`cash`] says.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn add_cash(game: &Game, dollars: u32) -> Result<String, String> {
    use crate::player::mem;
    if !known_build(game) {
        return Err("Not this build: the inventory's places are known on 1.0.2.1 only.".into());
    }
    // SAFETY: forwarded from this function's contract.
    let (pocket, who) = unsafe { played_pocket(game) };
    let at = cash_amount_at(game.base, pocket)
        .ok_or_else(|| format!("{who}'s cash was not found in the inventory"))?;
    let before = mem::read_vec(at, 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or("unreadable")?;
    if before >= CASH_CAP {
        return Ok(format!(
            "{who}'s cash already {before} $ (the game's cap is {CASH_CAP})"
        ));
    }
    let after = before.saturating_add(dollars).min(CASH_CAP);
    if !mem::write(at, &after.to_le_bytes()) {
        return Err("the cash could not be written".into());
    }
    Ok(format!("{who}'s cash {before} -> {after} $"))
}

/// Cash written over what an inventory held.
#[derive(Debug)]
pub(super) struct Written {
    at: usize,
    before: u32,
}

impl Written {
    /// It was not the player's: back to what it was.
    pub(super) fn undo(&self) {
        crate::player::mem::write(self.at, &self.before.to_le_bytes());
    }
}

/// Adds `dollars` to the cash in the inventory at `inventory`, up to the title's cap, as [`add_cash`] does to one
/// character's.
///
/// # Safety
/// As [`add_cash`]; `inventory` is one of the title's.
pub(super) unsafe fn add_cash_of(game: &Game, inventory: usize, dollars: u32) -> Result<Written, String> {
    use crate::player::mem;
    if !known_build(game) {
        return Err("Not this build: the inventory's places are known on 1.0.2.1 only.".into());
    }
    let at = cash_amount_in(inventory).ok_or("no cash in the player's inventory")?;
    let before = mem::read_vec(at, 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or("unreadable")?;
    let after = before.saturating_add(dollars).min(CASH_CAP.max(before));
    if !mem::write(at, &after.to_le_bytes()) {
        return Err("the cash could not be written".into());
    }
    Ok(Written { at, before })
}

/// 1.0.2.1: where the title keeps its local player's ped; the places below are this build's only, so a build whose
/// player place is elsewhere (or an image too small to hold it) is not this one.
pub(super) const BUILD_PLAYER_PED: usize = 0x0AB5_6E38;

pub(super) fn known_build(game: &Game) -> bool {
    game.sites.get(crate::game_actions::Site::PlayerPed) == Some(BUILD_PLAYER_PED)
        && game.size >= BUILD_PLAYER_PED + 8
}

unsafe fn fix_tyres(game: &Game) -> Result<String, String> {
    for tyre in TYRES {
        // SAFETY: SET_VEHICLE_TYRE_FIXED takes the vehicle and a tyre's number.
        unsafe { game.on_vehicle(SET_VEHICLE_TYRE_FIXED, &[tyre]) }?;
    }
    Ok("the vehicle's tyres fixed".into())
}

unsafe fn refuel(game: &Game) -> Result<String, String> {
    // SAFETY: SET_VEHICLE_FUEL_SHARE takes the vehicle and a float.
    unsafe { game.on_vehicle(SET_VEHICLE_FUEL_SHARE, &[float(1.0)]) }?;
    Ok("the vehicle's tank filled".into())
}

unsafe fn tyres(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: SET_VEHICLE_TYRES_CAN_BURST takes the vehicle and a BOOL: they cannot burst while this is on.
    unsafe { game.on_vehicle(SET_VEHICLE_TYRES_CAN_BURST, &[u64::from(!on)]) }
}

unsafe fn lights(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: SET_VEHICLE_HAS_UNBREAKABLE_LIGHTS takes the vehicle and a BOOL.
    unsafe { game.on_vehicle(SET_VEHICLE_HAS_UNBREAKABLE_LIGHTS, &[u64::from(on)]) }
}

unsafe fn no_shake(game: &Game, on: bool) -> Result<(), String> {
    if on {
        // SAFETY: STOP_GAMEPLAY_CAM_SHAKING takes a BOOL (at once).
        unsafe { game.native(STOP_GAMEPLAY_CAM_SHAKING, &[1]) }?;
    }
    Ok(())
}

unsafe fn flee(game: &Game, on: bool) -> Result<(), String> {
    if on {
        // SAFETY: it takes the player's ped, and holds for this update.
        unsafe { game.on_player(SET_ALL_RANDOM_PEDS_FLEE, &[]) }?;
    }
    Ok(())
}

unsafe fn burnout(game: &Game, on: bool) -> Result<(), String> {
    if on {
        // SAFETY: SET_ENTITY_VELOCITY takes the vehicle and a vector of two slots.
        unsafe { game.on_vehicle(SET_ENTITY_VELOCITY, &[0, 0]) }?;
    }
    Ok(())
}

unsafe fn launch(game: &Game) -> Result<String, String> {
    // SAFETY: forwarded from this function's contract.
    if unsafe { game.vehicle_ref() }.is_ok() {
        return Err("in a vehicle: use the vehicle's own launch".into());
    }
    // SAFETY: as above.
    let here = unsafe { game.world_position() }.ok_or("no player")?;
    *RISING.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), here[2] - FEET));
    Ok("up".into())
}

/// The start and the height of a launch going on. A standing ped does not take a velocity (SET_ENTITY_VELOCITY left
/// it on the ground), so it is set higher at each update, as fast as the throw would go, up to its top.
static RISING: Mutex<Option<(Instant, f32)>> = Mutex::new(None);
/// How far over its feet a ped's place is.
const FEET: f32 = 1.0;
/// Metres a second up, and the pull.
const THROW: f32 = 12.0;
const PULL: f32 = 9.81;

/// How high over its start a launch is after `seconds`; none once it is at its top.
fn risen(seconds: f32) -> Option<f32> {
    (seconds < THROW / PULL).then(|| THROW * seconds - PULL * seconds * seconds / 2.0)
}

/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn rise(game: &Game) {
    let mut rising = RISING.lock().unwrap_or_else(|e| e.into_inner());
    let Some((since, from)) = *rising else { return };
    // SAFETY: forwarded from this function's contract.
    let done = match (risen(since.elapsed().as_secs_f32()), unsafe { game.world_position() }) {
        // SAFETY: as above.
        (Some(up), Some(here)) => unsafe { set_place(game, [here[0], here[1], from + up]) }.is_err(),
        _ => true,
    };
    if done {
        *rising = None;
    }
}

unsafe fn launch_vehicle(game: &Game) -> Result<String, String> {
    // SAFETY: as above, on the vehicle.
    unsafe { game.on_vehicle(SET_ENTITY_VELOCITY, &[0, float(25.0)]) }.map(|()| "up".into())
}

unsafe fn max_health(game: &Game) -> Result<String, String> {
    // SAFETY: the ped and an int; then the ped, an int, no killer (two slots) and two BOOLs.
    unsafe {
        game.on_player(SET_PED_MAX_HEALTH, &[200])?;
        game.on_player(SET_ENTITY_HEALTH, &[200, 0, 0, 0, 0])?;
    }
    Ok("200".into())
}

/// The character who is not played.
unsafe fn second(game: &Game) -> Result<[u64; 2], String> {
    // SAFETY: it takes nothing and gives a reference of two slots.
    let other = unsafe { game.native(GET_SECONDARY_PLAYER_PED, &[]) }?;
    // SAFETY: forwarded from this function's contract.
    let me = unsafe { game.player_ref() }?;
    if other[0] == 0 || [other[0], other[1]] == me {
        return Err("the other character is not in the world now".into());
    }
    Ok([other[0], other[1]])
}

unsafe fn bring_second(game: &Game) -> Result<String, String> {
    // SAFETY: forwarded from this function's contract.
    let (other, here) = unsafe { (second(game)?, game.world_position().ok_or("no player")?) };
    let ahead = game.forward().unwrap_or([0.0, 1.0, 0.0]);
    let [x, y, z] = [here[0] + ahead[0] * 1.5, here[1] + ahead[1] * 1.5, here[2]].map(f32::to_bits);
    let place = [u64::from(x) | u64::from(y) << 32, u64::from(z)];
    // SAFETY: SET_ENTITY_COORDS with its nine slots, as [`set_place`] gives them.
    unsafe { game.native(SET_ENTITY_COORDS, &[other[0], other[1], place[0], place[1], 0, 0, 0, 1, 0]) }?;
    Ok("the other character is here".into())
}

unsafe fn to_second(game: &Game) -> Result<String, String> {
    // SAFETY: GET_ENTITY_COORDS with the reference's two slots and its flag.
    let out = unsafe {
        let other = second(game)?;
        game.native(super::GET_ENTITY_COORDS, &[other[0], other[1], 1])?
    };
    let [x, y, z] = [out[0] as u32, (out[0] >> 32) as u32, out[1] as u32].map(f32::from_bits);
    if !(x.is_finite() && y.is_finite() && z.is_finite()) || (x == 0.0 && y == 0.0) {
        return Err(format!("the other character's place does not read ({x}, {y}, {z})"));
    }
    // SAFETY: forwarded from this function's contract.
    unsafe { set_place_or_travel(game, [x + 1.5, y, z], false) }?;
    Ok("beside the other character".into())
}

unsafe fn fires_out(game: &Game) -> Result<String, String> {
    // SAFETY: forwarded from this function's contract.
    let here = unsafe { game.world_position() }.ok_or("no player")?;
    let [x, y, z] = here.map(f32::to_bits);
    // SAFETY: a place of two slots and a float.
    unsafe { game.native(STOP_FIRE_IN_RANGE, &[u64::from(x) | u64::from(y) << 32, u64::from(z), float(50.0)]) }?;
    Ok("put out within 50 m".into())
}

unsafe fn keep_health(game: &Game, on: bool) -> Result<(), String> {
    if !on {
        return Ok(());
    }
    // SAFETY: the ped (two slots), then what each takes; the killer is nobody (two slots).
    unsafe {
        let me = game.player_ref()?;
        let now = game.native(GET_ENTITY_HEALTH, &me)?[0] as u32 as i32;
        let most = game.native(GET_ENTITY_MAX_HEALTH, &[me[0], me[1], 0])?[0] as u32 as i32;
        // Not one who is dying: the title's own wake-up follows.
        if now > 0 && now < most {
            game.native(SET_ENTITY_HEALTH, &[me[0], me[1], most as u64, 0, 0, 0, 0])?;
        }
    }
    Ok(())
}

unsafe fn auto_repair(game: &Game, on: bool) -> Result<(), String> {
    if !on {
        return Ok(());
    }
    // SAFETY: each takes the vehicle.
    unsafe {
        let car = game.vehicle_ref()?;
        let health = |out: [u64; 4]| f32::from_bits(out[0] as u32);
        let engine = health(game.native(GET_VEHICLE_ENGINE_HEALTH, &car)?);
        let body = health(game.native(GET_VEHICLE_BODY_HEALTH, &car)?);
        // Both go from 1 (whole) to 0 in this title.
        if engine < 0.95 || body < 0.95 {
            game.native(SET_VEHICLE_FIXED, &car)?;
        }
    }
    Ok(())
}

unsafe fn vehicle_no_gravity(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: the vehicle and a BOOL (gravity on).
    unsafe { game.on_vehicle(SET_VEHICLE_GRAVITY, &[u64::from(!on)]) }
}

unsafe fn vehicle_invisible(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: the vehicle and a BOOL.
    unsafe { game.on_vehicle(SET_ENTITY_VISIBLE, &[u64::from(!on)]) }
}

unsafe fn full_beam(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: the vehicle and a BOOL.
    unsafe { game.on_vehicle(SET_VEHICLE_FULLBEAM, &[u64::from(on)]) }
}

unsafe fn locked_doors(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: the vehicle and an int (1 unlocked, 2 locked).
    unsafe { game.on_vehicle(SET_VEHICLE_DOORS_LOCKED, &[if on { 2 } else { 1 }]) }
}

unsafe fn no_cops(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: a BOOL.
    unsafe { game.native(SET_CREATE_RANDOM_COPS, &[u64::from(!on)]) }.map(|_| ())
}

unsafe fn no_trains(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: a BOOL.
    unsafe { game.native(SET_RANDOM_TRAINS, &[u64::from(!on)]) }.map(|_| ())
}

unsafe fn no_boats(game: &Game, on: bool) -> Result<(), String> {
    // SAFETY: a BOOL.
    unsafe { game.native(SET_RANDOM_BOATS, &[u64::from(!on)]) }.map(|_| ())
}

unsafe fn extinguish(game: &Game) -> Result<String, String> {
    // SAFETY: the ped and two BOOLs.
    unsafe { game.on_player(STOP_ENTITY_FIRE, &[0, 1]) }.map(|()| "out".into())
}

unsafe fn drop_weapon(game: &Game) -> Result<String, String> {
    // SAFETY: the ped, a BOOL, an int and two BOOLs.
    unsafe { game.on_player(MAKE_PED_DROP_WEAPON, &[1, 0, 0, 0]) }.map(|()| "asked".into())
}

unsafe fn explode(game: &Game) -> Result<String, String> {
    // SAFETY: the vehicle, two BOOLs and nobody (two slots).
    unsafe { game.on_vehicle(EXPLODE_VEHICLE, &[1, 0, 0, 0]) }.map(|()| "asked".into())
}

unsafe fn burst_tyres(game: &Game) -> Result<String, String> {
    for tyre in TYRES {
        // SAFETY: the vehicle, an int, a BOOL and a float.
        unsafe { game.on_vehicle(SET_VEHICLE_TYRE_BURST, &[tyre, 1, float(1000.0)]) }?;
    }
    Ok("every tyre".into())
}

unsafe fn break_doors(game: &Game) -> Result<String, String> {
    for door in 0..6 {
        // SAFETY: the vehicle, an int and a BOOL.
        unsafe { game.on_vehicle(SET_VEHICLE_DOOR_BROKEN, &[door, 0]) }?;
    }
    Ok("every door".into())
}

unsafe fn push(game: &Game) -> Result<String, String> {
    // SAFETY: the vehicle, a float (metres a second) and a BOOL.
    unsafe { game.on_vehicle(SET_VEHICLE_FORWARD_SPEED, &[float(45.0), 0]) }.map(|()| "45 m/s".into())
}

unsafe fn stop(game: &Game) -> Result<String, String> {
    // SAFETY: as above.
    unsafe { game.on_vehicle(SET_VEHICLE_FORWARD_SPEED, &[float(0.0), 0]) }.map(|()| "stopped".into())
}

unsafe fn explosion(game: &Game) -> Result<String, String> {
    // SAFETY: forwarded from this function's contract.
    let here = unsafe { game.world_position() }.ok_or("no player")?;
    let ahead = game.forward().unwrap_or([0.0, 1.0, 0.0]);
    let at = [here[0] + ahead[0] * 15.0, here[1] + ahead[1] * 15.0, here[2]];
    leonida_hle::online::share::makes_an_explosion(at);
    let [x, y, z] = at.map(f32::to_bits);
    let place = [u64::from(x) | u64::from(y) << 32, u64::from(z)];
    // SAFETY: the place (two slots), an int, a float, two BOOLs and a float.
    unsafe { game.native(ADD_EXPLOSION, &[place[0], place[1], 0, float(1.0), 1, 0, float(1.0)]) }?;
    Ok("15 m ahead".into())
}

unsafe fn random_weather(game: &Game) -> Result<String, String> {
    // SAFETY: two BOOLs.
    unsafe { game.native(SET_RANDOM_WEATHER_TYPE, &[0, 0]) }?;
    Ok("another weather".into())
}

unsafe fn flip(game: &Game) -> Result<String, String> {
    // SAFETY: SET_VEHICLE_ON_GROUND_PROPERLY takes the vehicle, a BOOL, an int and a BOOL.
    unsafe { game.on_vehicle(SET_VEHICLE_ON_GROUND_PROPERLY, &[1, 0, 0]) }
        .map(|()| "the vehicle set upright".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_is_once_and_counted() {
        let ids: Vec<&str> = toggles()
            .map(|(_, t)| t.id)
            .chain(ACTIONS.iter().map(|a| a.id))
            .collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len(), "an item is in the tables twice");
        assert_eq!(toggles().count(), COUNT);
        let pages = leonida_menu::tree::pages();
        let kind = |id: &str| {
            pages
                .iter()
                .flat_map(|p| &p.items)
                .find(|item| item.id == id)
                .map(|item| item.kind.clone())
        };
        for (_, t) in toggles() {
            assert!(
                matches!(kind(t.id), Some(leonida_menu::model::Kind::Toggle)),
                "{} is not a toggle of the menu",
                t.id
            );
        }
        for a in &ACTIONS {
            assert!(
                matches!(kind(a.id), Some(leonida_menu::model::Kind::Action)),
                "{} is not an action of the menu",
                a.id
            );
        }
    }

    #[test]
    fn every_vehicle_option_that_stays_has_its_normal_state() {
        for (_, t) in toggles().filter(|(_, t)| t.id.starts_with("vehicle.")) {
            // These leave nothing on the vehicle.
            let passing = ["vehicle.auto_repair", "vehicle.burnout", "vehicle.seatbelt", "vehicle.spawn_inside"];
            assert_eq!(vehicle_normal(t.id).is_none(), passing.contains(&t.id), "{}", t.id);
        }
    }

    #[test]
    fn floats_go_in_the_low_half() {
        assert_eq!(float(1.0), 0x3F80_0000);
        assert_eq!(float(0.0), 0);
    }

    #[test]
    fn turning_off_one_clip_toggle_keeps_the_other() {
        set("weapons.no_reload", true);
        set("weapons.infinite_ammo", true);
        set("weapons.no_reload", false);
        assert_eq!(infinite_clip(), 1);
        set("weapons.infinite_ammo", false);
        assert_eq!(infinite_clip(), 0);
    }

    #[test]
    fn set_marks_a_change_and_keeps_up_by_its_rule() {
        let (i, t) = toggle("player.fast_run").unwrap();
        assert!(set("player.fast_run", true).is_some());
        assert!(CHANGED[i].load(Ordering::Relaxed));
        assert_eq!(value("player.fast_run"), Some(true));
        assert!(due(i, t, 5), "given at every update");
        set("player.fast_run", false);
        assert!(!due(i, t, 5));
        assert!(
            set("player.god", true).is_none(),
            "god mode is the parent module's"
        );
    }

    #[test]
    fn item_names_hash_as_the_title_does() {
        assert_eq!(joaat("currency_cash"), 0x7C40_7083);
        assert_eq!(joaat("CURRENCY_CASH"), joaat("currency_cash"));
        assert_eq!(
            joaat("ganado"),
            0xCB84_DF29,
            "the vehicle's name hash seen next to its item list"
        );
    }

    #[test]
    fn the_cash_filled_is_the_played_characters() {
        let lucia = (LUCIA_POCKET, "Lucia");
        let jason = (JASON_POCKET, "Jason");
        // Another model the menu has (`cs_mandy`).
        let skin = 0x9546_0bfd_b390_7738;
        assert_eq!(pocket_of(Some(LUCIA_MODEL), Some(JASON_MODEL)), lucia);
        assert_eq!(pocket_of(Some(LUCIA_MODEL), None), lucia);
        assert_eq!(pocket_of(Some(JASON_MODEL), Some(LUCIA_MODEL)), jason);
        assert_eq!(pocket_of(Some(JASON_MODEL), None), jason);
        // Another model worn, or the played one unread: the character not played tells.
        assert_eq!(pocket_of(Some(skin), Some(JASON_MODEL)), lucia);
        assert_eq!(pocket_of(Some(skin), Some(LUCIA_MODEL)), jason);
        assert_eq!(pocket_of(None, Some(JASON_MODEL)), lucia);
        assert_eq!(pocket_of(None, Some(LUCIA_MODEL)), jason);
        // Nothing tells: Jason's, as before.
        assert_eq!(pocket_of(Some(skin), None), jason);
        assert_eq!(pocket_of(None, None), jason);
    }

    #[test]
    fn the_characters_models_are_the_menus() {
        let model = |key| leonida_menu::peds::with_key(key).map(|p| p.model);
        assert_eq!(model(LUCIA_MODEL), Some("player_story000_00"));
        assert_eq!(model(JASON_MODEL), Some("player_story000_01"));
    }
}
