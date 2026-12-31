//! Street lamps light the road from afar (`LEONIDA_STREET_LAMPS`).
//!
//! A globe lamp of the streets lights the ground with its close model alone, which the title draws out to some 60 m. Farther off there is only the
//! bright point of its distant light: at night the road ahead lies in the dark, and its light comes on as one drives up to it. The title knows where all
//! of them stand, from the table those points are drawn from. Each update of the game asks for a light at the lamps the camera may see, as a script would
//! with `DRAW_LIGHT_WITH_RANGE`: from where the close lamp ends to 850 m, in the lamp's own colour, in the evening and at night.
//!
//! The title's list of a frame's lamps has 384 places. Ours take what the others leave, the nearest first, and the farthest of them fade out before the
//! room is used up. The list needs one more thing for that: the lamps that belong to the city's things come last and stop where it is full, in an order that
//! changes from frame to frame, so some of a hotel's lamps would come and go. The rest of them are put in as every other lamp is, in the place of the
//! farthest.
//!
//! On by default. `LEONIDA_STREET_LAMPS=0` (or `off`) leaves the title's lamps alone.
//!
//! Adapted from a GPL-3.0-or-later port (native/NOTICE.md).
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};

use leonida_game::mips::CallSite;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// Once in each update, from this place alone: the title's update of the weather. (Whatever hooks that function is called with it.)
const UPDATE: CallSite = CallSite { rva: 0xB0_C9BD, target: 0x237_0F50 };
/// Where the lamps of the city's things come into the frame's list.
const CITY: CallSite = CallSite { rva: 0x3D7_5FA4, target: 0x25F_6020 };

/// What is called besides, and how each begins.
const PUT: usize = 0x22_8860;
const TAKE_LOCK: usize = 0x4B40;
const GIVE_LOCK: usize = 0x4D9_DAB0;
const CAMERA_PLACE: usize = 0x208_DC20;
const CAMERA_TURN: usize = 0x3CE_1A50;
const CAMERA_ANGLE: usize = 0x3CE_1A90;
const DRAW_LIGHT: usize = 0x3C3_4B80;
const KNOWN: [(usize, &[u8]); 8] = [
    (CITY.target, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8D, 0x0D, 0x9A, 0x48, 0x1C, 0x06]),
    (PUT, &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30]),
    (TAKE_LOCK, &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x28, 0x8B, 0x69, 0x1C]),
    (GIVE_LOCK, &[0x48, 0x8B, 0x01, 0xFF, 0x49, 0x10]),
    (CAMERA_PLACE, &[0xE9, 0xBB, 0xD4, 0xE9, 0x02]),
    (CAMERA_TURN, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x60, 0x48, 0x8D, 0x5C, 0x24, 0x20, 0x48, 0x89, 0xCF, 0x89]),
    (CAMERA_ANGLE, &[0xE9, 0x3B, 0x22, 0x6F, 0x01]),
    (DRAW_LIGHT, &[0x48, 0x83, 0xEC, 0x48, 0xC5, 0xF8, 0x28, 0x11, 0xC5, 0xFA, 0x10, 0x44, 0x24, 0x70, 0xC5, 0xFA]),
];

/// The list of the frame's lamps: how many are in it, its lock, and how many it holds.
const LISTED: usize = 0x88C_D814;
const LOCK: usize = 0x87B_A8C8;
const PLACES: usize = 384;
/// The lamps of the city's things: how many rows, where they are, and how far off each is, by its number. A row is so long, and has its number there (all ones: no
/// lamp).
const CITY_COUNT: usize = 0x765_B054;
const CITY_ROWS: usize = 0x765_B058;
const CITY_FAR: usize = 0x765_A6F8;
const CITY_ROW: usize = 0x3E0;
const CITY_NUMBER: usize = 0x3D0;
/// The distant lights: whether they are loaded, and their table (room, count, tiles).
const READY: usize = 0x6B5_26EC;
const TILES: usize = 0x898_2230;
/// How much farther out than usual the title draws everything in this frame: the player's draw distance, and how far the view is zoomed in.
const DRAWN: usize = 0xA15_E100;

/// So many places stay free, for lamps that come into sight from one frame to the next.
const SPARE: usize = 40;
/// Where the light under a lamp ends, and over how many metres it fades until there.
const END: f32 = 850.0;
const FADE: f32 = 200.0;
/// It takes over from the close lamp between these. Both move with [`DRAWN`], as the close one's end does.
const NEAR: [f32; 2] = [52.0, 66.0];
/// How far the light of one reaches, in metres.
const RANGE: f32 = 12.0;

/// The program, once all is in place; where its clock is.
static BASE: AtomicUsize = AtomicUsize::new(0);
static CLOCK: AtomicUsize = AtomicUsize::new(0);
/// How many places the lamps of others took of late, and how many ours took in this frame.
static OTHERS: AtomicUsize = AtomicUsize::new(PLACES);
static OURS: AtomicUsize = AtomicUsize::new(0);
/// Those of others in the frame before, for the log.
static LISTED_NOW: AtomicUsize = AtomicUsize::new(0);

/// # Safety
/// There is a `T` at `at`.
unsafe fn get<T: Copy>(at: usize) -> T {
    // SAFETY: by contract.
    unsafe { (at as *const T).read_unaligned() }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How far the evening is, of one, by the title's hour, minute and second: nought from 7 to 17 o'clock, all of it from 19 to 5.
fn evening([hour, minute, second]: [i32; 3]) -> f32 {
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) || !(0..60).contains(&second) {
        return 0.0;
    }
    let hour = hour as f32 + minute as f32 / 60.0 + second as f32 / 3600.0;
    smooth(((hour - 12.0).abs() - 5.0) / 2.0)
}

/// How much of its light a lamp gets at this distance, squared, with everything drawn `drawn` times as far out.
fn share(square: f32, drawn: f32) -> f32 {
    if square >= END * END {
        return 0.0;
    }
    let drawn = if drawn.is_finite() { drawn.clamp(0.25, 4.0) } else { 1.0 };
    let [from, to] = NEAR.map(|d| (d * drawn).powi(2));
    if square <= from {
        return 0.0;
    }
    smooth((END - square.sqrt()) / FADE) * smooth((square - from) / (to - from))
}

/// The table says of no light what it belongs to. A street lamp is known by what its close model's light has: colour, power and preset.
fn is_lamp(colour: u32, power: f32, preset: u16) -> bool {
    match (colour, preset) {
        (0xFFE5_F2FF, 0) => [64.0, 120.0, 218.0, 250.0, 500.0].contains(&power),
        (0xFFFF_DDCB, 0) => (power - 368.63).abs() < 0.01,
        (0xFFD0_FFF0, 0) => power == 320.0,
        (0xFFB5_F6FF, 0) => power == 40.0,
        (0xFFD7_FFF9, 0) | (0xFF00_5AFF, 6) => power == 325.0,
        (0xFFF2_E1FF, 4) => power == 500.0,
        // The amber ones between two roadways, and those of paths.
        (0xFF0E_89FF, 7) => power == 800.0,
        (0xFFF2_E1FF, 7) => power == 160.0,
        (0xFF57_A7FF, 7) => power == 636.0,
        _ => false,
    }
}

/// What others may need, who needed `were` places before and `are` now: more at once, less only bit by bit.
fn needed(were: usize, are: usize) -> usize {
    are.max(were.saturating_sub(1)).min(PLACES)
}

/// The most lamps there were at once so far, ours and others', for the log: what is worth a line is told, each time it has grown by this many.
const WORTH_A_LINE: usize = 32;

#[derive(Default)]
struct Most {
    ours: usize,
    others: usize,
    /// What the last line said.
    said: [usize; 2],
}

impl Most {
    /// Whether there is a new line, with `ours` and `others` in this frame.
    fn look(&mut self, ours: usize, others: usize) -> bool {
        (self.ours, self.others) = (self.ours.max(ours), self.others.max(others));
        let grew = self.ours >= self.said[0] + WORTH_A_LINE || self.others >= self.said[1] + WORTH_A_LINE;
        if grew {
            self.said = [self.ours, self.others];
        }
        grew
    }
}

/// How far out ours may reach with `room` places for them, given how far off each is, nearest first: a fifth of the room is for those that fade.
fn reach(mut far: impl ExactSizeIterator<Item = f32>, room: usize) -> f32 {
    far.nth(room * 4 / 5).map_or(END, |far| far.min(END))
}

/// The street lamps of a tile of the table by their numbers in it, and what they were found in: another tile in its place is looked through anew.
#[derive(Default)]
struct Tile {
    found_in: [usize; 4],
    lamps: Vec<u16>,
}

impl Tile {
    /// `data` is a tile with `count` lights: lists one behind the other, each an address and a count in 16 bytes.
    ///
    /// # Safety
    /// It is one of the title's, on the thread that changes them.
    unsafe fn look(&mut self, data: usize, count: usize, id: usize) {
        /// Places, colours, powers, marks, presets, kinds, and one more mark.
        const LISTS: [usize; 7] = [0, 1, 2, 6, 8, 9, 10];
        // SAFETY: by contract; a list is read only where it is there and as long as the tile says.
        unsafe {
            let found_in = [data, get(data), count, id];
            if self.found_in == found_in {
                return;
            }
            self.found_in = [0; 4];
            self.lamps.clear();
            let [places, colours, powers, marks, presets, kinds, more] = LISTS.map(|k| get::<usize>(data + 16 * k));
            let whole = LISTS.iter().all(|k| usize::from(get::<u16>(data + 16 * k + 8)) == count);
            if !whole || [places, colours, powers, marks, presets, kinds, more].contains(&0) {
                return;
            }
            self.lamps.extend((0..count).filter(|&n| {
                // (Points that stand still and have current: no spots, no traffic lights.)
                get::<u8>(kinds + n) == 1
                    && get::<u8>(more + n) == 0
                    && get::<u16>(marks + 2 * n) == 0
                    && is_lamp(get(colours + 4 * n), get(powers + 4 * n), get(presets + 2 * n))
            }).map(|n| n as u16));
            self.found_in = found_in;
        }
    }
}

#[repr(C, align(16))]
#[derive(Default)]
struct Vector([f32; 4]);

/// A lamp the camera may see: how far off, where, its colour and its power.
struct Seen {
    far: f32,
    place: [f32; 3],
    colour: u32,
    power: f32,
}

/// In place of the call of [`CITY`].
extern "system" fn city() {
    let base = BASE.load(Relaxed);
    // SAFETY: the title's functions with their arguments, on the thread and at the moment it calls them; its rows, which nobody else changes then. The lock is given
    // back by the first of them before it is taken here.
    unsafe {
        let before = get::<u32>(base + LISTED) as usize;
        std::mem::transmute::<usize, extern "system" fn()>(base + CITY.target)();
        let (count, rows, far) = (get::<u32>(base + CITY_COUNT) as usize, get::<usize>(base + CITY_ROWS), get::<usize>(base + CITY_FAR));
        let ours = OURS.swap(0, Relaxed);
        if rows == 0 || far == 0 || count > PLACES {
            return;
        }
        let rows = (0..count).map(|n| rows + n * CITY_ROW).filter(|row| get::<u32>(row + CITY_NUMBER) != u32::MAX);
        let others = before.saturating_sub(ours) + rows.clone().count();
        LISTED_NOW.store(others, Relaxed);
        OTHERS.store(needed(OTHERS.load(Relaxed), others), Relaxed);
        // (The title looks whether the list is full behind each lamp, so one was put in at any rate.)
        let mut left = rows.skip(PLACES.saturating_sub(before).max(1)).peekable();
        if left.peek().is_none() {
            return;
        }
        let lock = |f: usize| std::mem::transmute::<usize, extern "system" fn(usize)>(base + f)(base + LOCK);
        let put = std::mem::transmute::<usize, extern "system" fn(usize, f32) -> i32>(base + PUT);
        lock(TAKE_LOCK);
        for row in left {
            put(row, get(far + 8 * get::<u32>(row + CITY_NUMBER) as usize + 4));
        }
        lock(GIVE_LOCK);
    }
}

/// In place of the call of [`UPDATE`].
extern "system" fn update() {
    // SAFETY: the function this stands in for, without arguments, and then ours on the same thread.
    unsafe {
        std::mem::transmute::<usize, extern "system" fn()>(BASE.load(Relaxed) + UPDATE.target)();
        light();
    }
}

/// Asks for this frame's lights.
///
/// # Safety
/// The title runs, and this is its thread that updates the weather.
unsafe fn light() {
    static ALL: Mutex<Vec<Tile>> = Mutex::new(Vec::new());
    static REACH: Mutex<f32> = Mutex::new(0.0);
    let base = BASE.load(Relaxed);
    OURS.store(0, Relaxed);
    // SAFETY: a variable of the title's: the date is four numbers, and the time of day behind them.
    let evening = evening(unsafe { get(CLOCK.load(Relaxed) + 16) });
    let room = (PLACES - SPARE).saturating_sub(OTHERS.load(Relaxed));
    if evening == 0.0 || room == 0 {
        return;
    }
    // SAFETY: the table the title draws its distant lights from, on the thread that changes it; its functions with their signatures.
    unsafe {
        let [most, count] = get::<[u32; 2]>(base + TILES);
        let tiles_at = get::<usize>(base + TILES + 8);
        if get::<u8>(base + READY) != 1 || count > most || most > 0xFFFF || tiles_at == 0 {
            return;
        }
        let (mut eye, mut turn) = (Vector::default(), Vector::default());
        std::mem::transmute::<usize, extern "system" fn(&mut Vector)>(base + CAMERA_PLACE)(&mut eye);
        std::mem::transmute::<usize, extern "system" fn(&mut Vector, i32)>(base + CAMERA_TURN)(&mut turn, 2);
        let angle = std::mem::transmute::<usize, extern "system" fn() -> f32>(base + CAMERA_ANGLE)();
        let view = View::new(eye.0, turn.0, angle);
        let drawn = get::<f32>(base + DRAWN);

        let mut seen = Vec::new();
        let mut all = ALL.lock().unwrap_or_else(PoisonError::into_inner);
        all.resize_with(count as usize, Tile::default);
        for (n, tile) in all.iter_mut().enumerate() {
            let row = tiles_at + 64 * n;
            let data = get::<usize>(row + 32);
            let lights = if data == 0 { 0 } else { usize::from(get::<u16>(data + 88)) };
            if lights == 0 {
                continue;
            }
            tile.look(data, lights, get::<u32>(row + 48) as usize);
            let [places, colours, powers] = [0, 1, 2].map(|k| get::<usize>(data + 16 * k));
            for n in tile.lamps.iter().map(|&n| usize::from(n)) {
                let place = get::<[f32; 3]>(places + 12 * n);
                let (square, there) = view.sees(place);
                let share = if there { share(square, drawn) } else { 0.0 };
                if share > 0.0 {
                    let power = get::<f32>(powers + 4 * n) * 0.65 * share * view.covers(square) * evening;
                    seen.push(Seen { far: square.sqrt(), place, colour: get(colours + 4 * n), power });
                }
            }
        }
        seen.sort_unstable_by(|a, b| a.far.total_cmp(&b.far));
        // (How far they reach changes slowly, or the farthest would come and go with others' lamps.)
        let mut now = REACH.lock().unwrap_or_else(PoisonError::into_inner);
        *now += (reach(seen.iter().map(|s| s.far), room) - *now) * 0.08;
        let before = get::<u32>(base + LISTED);
        let draw = std::mem::transmute::<usize, extern "system" fn(&Vector, i32, i32, i32, f32, f32)>(base + DRAW_LIGHT);
        for lamp in seen.iter().take(room) {
            // (Those out at [`END`] have faded by themselves.)
            let fades = if *now > END - 1.0 { 1.0 } else { smooth((*now - lamp.far) / (*now * 0.3).max(1.0)) };
            if fades > 0.0 {
                let [red, green, blue, _] = lamp.colour.to_le_bytes().map(i32::from);
                let [x, y, z] = lamp.place;
                draw(&Vector([x, y, z, 0.0]), red, green, blue, RANGE, lamp.power * fades);
            }
        }
        let ours = get::<u32>(base + LISTED).saturating_sub(before) as usize;
        OURS.store(ours, Relaxed);
        static MOST: Mutex<Most> = Mutex::new(Most { ours: 0, others: 0, said: [0; 2] });
        let mut most = MOST.lock().unwrap_or_else(PoisonError::into_inner);
        if most.look(ours, LISTED_NOW.load(Relaxed)) {
            tracing::info!("street lamps: at the most {} distant ones at once so far, beside {} other lights, of {PLACES}", most.ours, most.others);
        }
    }
}

/// Where the camera is and what it may see.
struct View {
    eye: [f32; 3],
    /// Sine and cosine of how far it looks up, and of where to.
    up: (f32, f32),
    to: (f32, f32),
    /// The tangent of half its angle.
    half: f32,
}

impl View {
    /// `turn` is in radians, `angle` in degrees.
    fn new([x, y, z, _]: [f32; 4], turn: [f32; 4], angle: f32) -> View {
        View { eye: [x, y, z], up: turn[0].sin_cos(), to: turn[2].sin_cos(), half: (angle.clamp(5.0, 160.0).to_radians() * 0.5).tan() }
    }

    /// How far off `place` is, squared, and whether it may be in the picture: in a wide cone, with room for a camera on its side, a wide screen and the light's own size.
    fn sees(&self, place: [f32; 3]) -> (f32, bool) {
        let [x, y, z] = std::array::from_fn(|k| place[k] - self.eye[k]);
        let ((sin_up, cos_up), (sin_to, cos_to)) = (self.up, self.to);
        let ahead = y * cos_to - x * sin_to;
        let (depth, side, up) = (ahead * cos_up + z * sin_up, x * cos_to + y * sin_to, z * cos_up - ahead * sin_up);
        let wide = (depth + 15.0) * self.half * 3.0 + 15.0;
        (x * x + y * y + z * z, depth >= -15.0 && side * side + up * up <= wide * wide)
    }

    /// Less light where it covers few points of the picture.
    fn covers(&self, square: f32) -> f32 {
        1.0 / (1.0 + square * self.half * self.half / 1_300_000.0)
    }
}

/// # Safety
/// The program of [`BUILD`] is mapped at `base`, and nothing of it runs yet.
unsafe fn place(base: usize) -> Result<(), String> {
    for (at, bytes) in KNOWN {
        // SAFETY: in the mapped program.
        if unsafe { std::slice::from_raw_parts((base + at) as *const u8, bytes.len()) } != bytes {
            return Err(format!("other code at title+{at:#x}"));
        }
    }
    // (Both before either is changed: ours in the list without the city's rest would have those come and go.)
    for site in [CITY, UPDATE] {
        // SAFETY: as above.
        if unsafe { std::slice::from_raw_parts((base + site.rva) as *const u8, 5) } != site.bytes() {
            return Err(format!("another call at title+{:#x}", site.rva));
        }
    }
    BASE.store(base, Relaxed);
    for (site, hook) in [(CITY, city as *const () as usize), (UPDATE, update as *const () as usize)] {
        // SAFETY: a direct call, compared, of a function without arguments that the hook goes on to; no title code runs yet.
        unsafe { leonida_loader::call_site(base + site.rva, &site.bytes(), hook) }.map_err(|e| format!("title+{:#x}: {e}", site.rva))?;
    }
    Ok(())
}

/// Has the distant street lamps of the title of build `blake3_hex` at `base` light the road, unless the switch has turned it off. Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    if !leonida_core::switch::on_by_default("LEONIDA_STREET_LAMPS") {
        tracing::info!("street lamps: only the close ones light the road, as the title has it (LEONIDA_STREET_LAMPS)");
        return;
    }
    if !blake3_hex.eq_ignore_ascii_case(BUILD) {
        return;
    }
    let Some(weather) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.weather) else { return };
    CLOCK.store(base + weather.schedule.clock, Relaxed);
    // SAFETY: the image is this build's (its hash), mapped at `base`, and no title code runs yet.
    match unsafe { place(base) } {
        Ok(()) => tracing::info!("street lamps: the distant ones light the road too (LEONIDA_STREET_LAMPS)"),
        Err(why) => tracing::warn!("street lamps: only the close ones light the road: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_distant_lamp_takes_over_where_the_close_one_ends() {
        let at = |far: f32| share(far * far, 1.0);
        assert_eq!([0.0, 20.0, 52.0, 850.0, 2000.0].map(at), [0.0; 5]);
        assert!((0.4..0.7).contains(&at(60.0)) && (0.4..0.6).contains(&at(750.0)));
        assert_eq!([66.5, 100.0, 649.0].map(at), [1.0; 3]);
        // With everything drawn farther out, or through a scope, the close one ends farther out too.
        assert_eq!([share(75.0 * 75.0, 1.5), share(105.0 * 105.0, 1.5), share(100.0 * 100.0, 2.0)], [0.0, 1.0, 0.0]);
        assert_eq!(share(100.0 * 100.0, f32::NAN), 1.0);
    }

    #[test]
    fn they_are_lit_from_the_evening_to_the_morning() {
        assert_eq!([0, 4, 5, 6, 7, 12, 17, 18, 19].map(|h| evening([h, 0, 0])), [1.0, 1.0, 1.0, 0.5, 0.0, 0.0, 0.0, 0.5, 1.0]);
        assert_eq!([evening([99, 0, 0]), evening([22, -1, 0])], [0.0; 2], "no time of day");
    }

    #[test]
    fn the_log_says_how_many_there_were_and_not_each_time() {
        let mut most = Most::default();
        let said = [(10, 20), (40, 20), (41, 21), (0, 0), (50, 60), (71, 60), (72, 60)].map(|(ours, others)| most.look(ours, others));
        assert_eq!(said, [false, true, false, false, true, false, false]);
        assert_eq!((most.ours, most.others, most.said), (72, 60, [50, 60]));
        assert!(most.look(82, 0));
    }

    #[test]
    fn others_have_their_places_first() {
        assert_eq!([needed(100, 300), needed(300, 100), needed(0, 0), needed(384, 500)], [300, 299, 0, 384]);
        let far = |n: usize| (0..n).map(|n| n as f32);
        assert_eq!([reach(far(80), 100), reach(far(200), 100), reach(far(200), 0), reach(far(0), 0)], [END, 80.0, 0.0, END]);
    }

    #[test]
    fn a_street_lamp_is_known_by_its_light() {
        assert!(is_lamp(0xFFE5_F2FF, 218.0, 0) && is_lamp(0xFF0E_89FF, 800.0, 7));
        assert!(!is_lamp(0xFFE5_F2FF, 0.0, 0) && !is_lamp(0xFF0E_89FF, 800.0, 0) && !is_lamp(0xFF00_00FF, 218.0, 0));
    }

    /// The camera at the origin looks north (`+y`), and once east: `turn` goes against the clock.
    #[test]
    fn only_what_is_ahead_is_seen() {
        let sees = |turn: f32, place| View::new([0.0; 4], [0.0, 0.0, turn, 0.0], 50.0).sees(place);
        assert_eq!(sees(0.0, [0.0, 300.0, 0.0]), (90_000.0, true));
        assert!(!sees(0.0, [0.0, -300.0, 0.0]).1 && !sees(0.0, [800.0, 100.0, 0.0]).1);
        assert!(sees(-std::f32::consts::FRAC_PI_2, [300.0, 0.0, 0.0]).1);
    }

    #[test]
    fn a_tile_is_looked_through_once() {
        let places = [[1.0f32, 2.0, 3.0]; 3];
        let (colours, powers) = ([0xFFE5_F2FFu32, 0xFFE5_F2FF, 0xFF00_00FF], [218.0f32; 3]);
        let (marks, presets, kinds, more) = ([0u16, 1, 0], [0u16; 3], [1u8; 3], [0u8; 3]);
        let mut data = [0usize; 22];
        for (k, at) in [
            (0, places.as_ptr() as usize),
            (1, colours.as_ptr() as usize),
            (2, powers.as_ptr() as usize),
            (6, marks.as_ptr() as usize),
            (8, presets.as_ptr() as usize),
            (9, kinds.as_ptr() as usize),
            (10, more.as_ptr() as usize),
        ] {
            (data[2 * k], data[2 * k + 1]) = (at, 3);
        }
        let mut tile = Tile::default();
        // SAFETY: lists of three, as they say.
        unsafe { tile.look(data.as_ptr() as usize, 3, 7) };
        assert_eq!(tile.lamps, [0], "the second has a mark, the third another colour");
        tile.lamps.clear();
        // SAFETY: as above.
        unsafe { tile.look(data.as_ptr() as usize, 3, 7) };
        assert!(tile.lamps.is_empty(), "the same tile is not looked through again");
        // SAFETY: as above.
        unsafe { tile.look(data.as_ptr() as usize, 2, 7) };
        assert!(tile.lamps.is_empty(), "lists of another length are not read");
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_code_this_goes_by_is_there() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let there = |at, len| leonida_core::title_code::in_file(&file, at, len).expect("in the file");
        for site in [CITY, UPDATE] {
            assert_eq!(there(site.rva, 5), site.bytes(), "{:#x}", site.rva);
        }
        for (at, bytes) in KNOWN {
            assert_eq!(there(at, bytes.len()), bytes, "{at:#x}");
        }
    }

    /// The city's own function with 330 lamps in the list already: it stops where the list is full, and the rest are put in after it. Stand-ins of the title's.
    #[test]
    fn all_of_the_citys_lamps_come_in_though_the_list_is_nearly_full() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        static PUT_IN: Mutex<Vec<(usize, f32)>> = Mutex::new(Vec::new());
        static LOCKED: AtomicUsize = AtomicUsize::new(0);
        extern "system" fn puts(row: usize, far: f32) -> i32 {
            assert_eq!(LOCKED.load(Relaxed), 1, "under the list's lock");
            PUT_IN.lock().unwrap().push((row, far));
            0
        }
        extern "system" fn takes(_: usize) {
            LOCKED.fetch_add(1, Relaxed);
        }
        extern "system" fn gives(_: usize) {
            LOCKED.fetch_sub(1, Relaxed);
        }
        extern "system" fn first() {
            // SAFETY: the test's image.
            unsafe { ((BASE.load(Relaxed) + LISTED) as *mut u32).write_unaligned(PLACES as u32) };
        }
        // SAFETY: a block of the test's own, which only has memory where something is written.
        let base = unsafe { VirtualAlloc(std::ptr::null(), 0x900_0000, MEM_RESERVE, PAGE_EXECUTE_READWRITE) } as usize;
        assert_ne!(base, 0);
        let write = |rva: usize, bytes: &[u8]| {
            // SAFETY: within that block.
            unsafe {
                assert!(!VirtualAlloc((base + rva) as *const _, bytes.len(), MEM_COMMIT, PAGE_EXECUTE_READWRITE).is_null());
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), (base + rva) as *mut u8, bytes.len());
            }
        };
        for (rva, to) in [
            (PUT, puts as *const () as usize),
            (TAKE_LOCK, takes as *const () as usize),
            (GIVE_LOCK, gives as *const () as usize),
            (CITY.target, first as *const () as usize),
        ] {
            // `mov rax, to; jmp rax`
            write(rva, &[&[0x48, 0xB8][..], &to.to_le_bytes(), &[0xFF, 0xE0]].concat());
        }
        let mut rows = vec![0u32; PLACES * CITY_ROW / 4];
        for n in 0..PLACES {
            rows[(n * CITY_ROW + CITY_NUMBER) / 4] = if n < 150 { 149 - n as u32 } else { u32::MAX };
        }
        let far: Vec<[f32; 2]> = (0..PLACES).map(|n| [0.0, 100.0 + n as f32]).collect();
        write(LISTED, &330u32.to_le_bytes());
        write(LOCK, &[0; 8]);
        write(CITY_COUNT, &(PLACES as u32).to_le_bytes());
        write(CITY_ROWS, &(rows.as_ptr() as usize).to_le_bytes());
        write(CITY_FAR, &(far.as_ptr() as usize).to_le_bytes());
        BASE.store(base, Relaxed);
        OURS.store(300, Relaxed);
        OTHERS.store(0, Relaxed);
        city();
        let put = PUT_IN.lock().unwrap();
        let expected: Vec<_> = (54..150).map(|n| (rows.as_ptr() as usize + n * CITY_ROW, 100.0 + (149 - n) as f32)).collect();
        assert_eq!(*put, expected, "54 went in before the list was full");
        assert_eq!((OTHERS.load(Relaxed), OURS.load(Relaxed), LOCKED.load(Relaxed)), (180, 0, 0));
    }
}
