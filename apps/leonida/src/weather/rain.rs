//! Rain that falls in free roam (`LEONIDA_RAIN_FIX`, on by default).
//!
//! The title keeps two amounts of rain. A weather type's data has one, and the clouds and the sky
//! follow it. The drops, and the wet ground after them, follow another, worked out each frame at
//! the camera ([`RainPlaces`]): the time cycle's, or, where the time cycle says so, that of a grid
//! around the camera the card fills with the clouds. In free roam the second stays at 0 under
//! nearly every weather that is called rain: the season's schedule is made of types that name a
//! wet kind (a shower, a drizzle) and carry a dry one's data, and even the title's own RAIN, whose
//! data rains, lets nothing fall. Missions and cutscenes bring their own and are not concerned.
//!
//! The title has a place for an amount its scripts ask for, which goes before the one it works
//! out. So, each frame, while the weather there is or the one that comes is of a wet kind:
//!
//! - a wet type whose data is dry is lent the data and the sky of the title's own type of that
//!   kind ([`Lent`]), so that clouds, wind and light go with the rain;
//! - the drops are asked for at the amount of the two types, as far as one has become the other,
//!   or more where the type's own modifier names more ([`Types::rain_of`]).
//!
//! Thunder keeps its data and its sky: it has its lightning, only the drops are added. And a type
//! that is a kind itself (the title's plain RAIN) is lent the precipitation modifier the season's
//! types of its kind name, so that its clouds rain and wet the ground ([`super::ground`]).
//! Everything is given back as it was when the weather turns dry, when a mission or a cutscene takes it, and
//! nothing is taken that something else has written: an amount asked for by a script (or by a
//! host's weather in a game played together) stays.
//!
//! What the title found by itself is said in the log at each change, so that a run tells why it
//! was dry.
//!
//! Adapted from a GPL-3.0 port, itself after a community fix (see docs/credits.md).

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use leonida_game::hooks::{RainPlaces, Weather, WeatherState};

use crate::player::mem;

/// A weather type's record: the hash of its name, the hashes of the eight time cycle modifiers it is put together
/// from (the sky's first), its data, and its kind (null for the first types, which are kinds themselves).
const RECORD: usize = leonida_loader::game_actions::WEATHER_TYPE_STRIDE;
const SKY_AT: usize = 0x04;
const MODIFIERS: usize = 8;
const DATA_AT: usize = 0x28;
const KIND_AT: usize = 0x30;
/// In a type's data: how hard it rains (f32).
const DATA_RAIN_AT: usize = 0x18;
/// How many of the first types are kinds, and the most types there can be.
const KINDS: usize = 17;
const MOST_TYPES: usize = 512;

/// Jenkins one-at-a-time of a lower-case name, as [`crate::game_actions::joaat`].
const fn hash(name: &str) -> u32 {
    let (name, mut h, mut i) = (name.as_bytes(), 0u32, 0);
    while i < name.len() {
        h = h.wrapping_add(name[i] as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

const DRIZZLE: u32 = hash("drizzle");
const RAIN: u32 = hash("rain");
const SHOWER: u32 = hash("shower");
const THUNDERSTORM: u32 = hash("thunderstorm");
const HURRICANE: u32 = hash("hurricane");

/// A kind of weather it rains in: its name's hash, the title's own type whose rain goes with it, and whether it keeps
/// its data and its sky.
const WET: [(u32, u32, bool); 11] = [
    (DRIZZLE, DRIZZLE, false),
    (RAIN, RAIN, false),
    (hash("heavyrain"), THUNDERSTORM, false),
    (SHOWER, SHOWER, false),
    (hash("showers"), SHOWER, false),
    (hash("heavyshower"), THUNDERSTORM, false),
    (THUNDERSTORM, THUNDERSTORM, false),
    (hash("tropicalstorm"), HURRICANE, false),
    (HURRICANE, HURRICANE, false),
    (hash("thunder"), RAIN, true),
    (hash("thunderlightning"), THUNDERSTORM, true),
];

/// Where a type names its precipitation modifier: the second of the eight.
const FALLS_AT: usize = SKY_AT + 4;

/// The precipitation modifier the season's types of a wet kind name. The types that are kinds themselves name none,
/// and the time cycle then lets no cloud rain under them: no curtain of rain far off, and a ground that stays dry.
fn falls_with(kind: u32) -> Option<u32> {
    const THUNDER: u32 = hash("thunder");
    Some(match kind {
        DRIZZLE => hash("w_mod_precip_60_drizzle"),
        RAIN | SHOWER => hash("w_mod_precip_100_rain"),
        THUNDERSTORM | THUNDER => hash("w_mod_precip_60_rain"),
        HURRICANE => hash("w_mod_precip_100_heavyrain"),
        _ => return None,
    })
}

/// A family of the title's precipitation modifiers (`w_mod_precip_<percent>_<family>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    /// `w_mod_precip_0`: none falls.
    None,
    Drizzle,
    Rain,
    Heavy,
}

/// The precipitation modifiers a type can be put together from, and how much each names.
const PRECIPITATION: [(u32, Family, f32); 16] = [
    (hash("w_mod_precip_0"), Family::None, 0.0),
    (hash("w_mod_precip_20_drizzle"), Family::Drizzle, 0.2),
    (hash("w_mod_precip_40_drizzle"), Family::Drizzle, 0.4),
    (hash("w_mod_precip_60_drizzle"), Family::Drizzle, 0.6),
    (hash("w_mod_precip_80_drizzle"), Family::Drizzle, 0.8),
    (hash("w_mod_precip_100_drizzle"), Family::Drizzle, 1.0),
    (hash("w_mod_precip_20_rain"), Family::Rain, 0.2),
    (hash("w_mod_precip_40_rain"), Family::Rain, 0.4),
    (hash("w_mod_precip_60_rain"), Family::Rain, 0.6),
    (hash("w_mod_precip_80_rain"), Family::Rain, 0.8),
    (hash("w_mod_precip_100_rain"), Family::Rain, 1.0),
    (hash("w_mod_precip_20_heavyrain"), Family::Heavy, 0.2),
    (hash("w_mod_precip_40_heavyrain"), Family::Heavy, 0.4),
    (hash("w_mod_precip_60_heavyrain"), Family::Heavy, 0.6),
    (hash("w_mod_precip_80_heavyrain"), Family::Heavy, 0.8),
    (hash("w_mod_precip_100_heavyrain"), Family::Heavy, 1.0),
];

/// The title's own type whose rain goes with a type of `kind` that has the modifier `falls`, and whether the type
/// keeps its data and sky. A shower takes the type its modifier's strength is nearest to: what is heard follows the
/// modifier. Thunder that says itself nothing falls stays dry.
fn wet(kind: u32, falls: Option<(Family, f32)>) -> Option<(u32, bool)> {
    let &(_, base, keeps) = WET.iter().find(|w| w.0 == kind)?;
    if keeps && falls.is_some_and(|f| f.0 == Family::None) {
        return None;
    }
    let base = match falls {
        Some((Family::Heavy, strength)) if base == SHOWER => {
            if strength >= 0.6 { THUNDERSTORM } else { RAIN }
        }
        Some((Family::Rain, strength)) if base == SHOWER && strength >= 0.6 => RAIN,
        Some((Family::Rain, strength)) if base == SHOWER && strength >= 0.4 => DRIZZLE,
        _ => base,
    };
    Some((base, keeps))
}

/// What the title has of its weather types now: where their records are, which are ours to write while its update
/// thread is here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Types {
    at: usize,
    count: usize,
}

/// What a type rains with: its data's address and its sky's hash.
type Look = (usize, u32);
/// A type that named no precipitation modifier, and the one it is lent.
type Named = (usize, u32);

/// A type lent the data and the sky of another while it rains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Lent {
    index: usize,
    kind: u32,
    own: Look,
    rainy: Look,
}

impl Types {
    /// The types at `at`, if they can be; `seen` are the ones whose memory was looked at last.
    fn new(at: usize, count: usize, seen: &mut Option<Types>) -> Option<Types> {
        let types = Types { at, count };
        if at == 0 || !at.is_multiple_of(8) || !(KINDS..=MOST_TYPES).contains(&count) {
            return None;
        }
        if *seen != Some(types) {
            if !writable(at, count * RECORD) {
                return None;
            }
            *seen = Some(types);
        }
        Some(types)
    }

    fn word(&self, index: usize, at: usize) -> Option<&AtomicU32> {
        // SAFETY: an aligned word of a record of the title's table, which was seen mapped and writable.
        (index < self.count).then(|| unsafe { AtomicU32::from_ptr((self.at + index * RECORD + at) as *mut u32) })
    }

    fn pointer(&self, index: usize, at: usize) -> Option<&AtomicUsize> {
        // SAFETY: as [`Self::word`], for an aligned pointer of the record.
        (index < self.count).then(|| unsafe { AtomicUsize::from_ptr((self.at + index * RECORD + at) as *mut usize) })
    }

    fn look(&self, index: usize) -> Option<Look> {
        Some((
            self.pointer(index, DATA_AT)?.load(Ordering::Relaxed),
            self.word(index, SKY_AT)?.load(Ordering::Relaxed),
        ))
    }

    /// The hash of a type's kind: the name its kind has, or its own for the types that are kinds; 0 for none.
    fn kind(&self, index: usize) -> Option<u32> {
        match self.pointer(index, KIND_AT)?.load(Ordering::Relaxed) {
            0 if index < KINDS => Some(self.word(index, 0)?.load(Ordering::Relaxed)),
            0 => Some(0),
            kind => read_word(kind),
        }
    }

    /// Whether type `index` is of a wet kind, whatever it says falls.
    fn is_wet(&self, index: i32) -> bool {
        let kind = usize::try_from(index).ok().and_then(|i| self.kind(i));
        kind.is_some_and(|kind| WET.iter().any(|w| w.0 == kind))
    }

    /// The title's own type of this name.
    fn named(&self, name: u32) -> Option<usize> {
        (0..self.count).find(|&i| self.word(i, 0).is_some_and(|w| w.load(Ordering::Relaxed) == name))
    }

    /// What the type's own precipitation modifier says falls. (The sky's place is left out: it may be lent.)
    fn falls(&self, index: usize, named: &[Named]) -> Option<(Family, f32)> {
        (1..MODIFIERS).find_map(|i| {
            let modifier = self.word(index, SKY_AT + 4 * i)?.load(Ordering::Relaxed);
            PRECIPITATION.iter().find(|p| p.0 == modifier && !named.contains(&(index, modifier))).map(|p| (p.1, p.2))
        })
    }

    /// The modifier a type that is a kind itself is to name for its clouds to rain.
    fn clouds_of(&self, index: i32) -> Option<Named> {
        let index = usize::try_from(index).ok().filter(|&i| i < KINDS)?;
        Some((index, falls_with(self.kind(index)?)?))
    }

    /// Names a modifier where the type names none. Whether it did.
    fn name(&self, (index, modifier): Named) -> bool {
        let at = self.word(index, FALLS_AT);
        at.is_some_and(|at| at.compare_exchange(0, modifier, Ordering::Relaxed, Ordering::Relaxed).is_ok())
    }

    /// Takes a modifier back, unless the title wrote another there. False while the type is not in the table.
    fn unname(&self, (index, modifier): Named) -> bool {
        let at = self.word(index, FALLS_AT);
        at.is_some_and(|at| {
            let _ = at.compare_exchange(modifier, 0, Ordering::Relaxed, Ordering::Relaxed);
            true
        })
    }

    /// How hard it is to rain under type `index`, and what the type is to be lent for it. `lent` is what it was
    /// before. `None` where something does not read: nothing is changed then.
    fn rain_of(&self, index: usize, lent: &[Lent], named: &[Named]) -> Option<(f32, Option<Lent>)> {
        let (kind, now) = (self.kind(index)?, self.look(index)?);
        let falls = self.falls(index, named);
        let Some((base, keeps)) = wet(kind, falls) else {
            return Some((rain_in(now.0)?, None));
        };
        // Its own look, also while ours is there; the title can put its data back alone in the middle of a change.
        let ours = lent.iter().find(|l| {
            (l.index, l.kind) == (index, kind) && (now.0 == l.rainy.0 || (now.0 == l.own.0 && now.1 == l.rainy.1))
        });
        let own = ours.map_or(now, |l| l.own);
        let rainy = self.look(self.named(base)?)?;
        let itself = rain_in(own.0)?;
        // Data that rains stays, with the sky of the rain; dry data gives way to the base's.
        let (data, amount) = if itself > 0.0 { (own.0, itself) } else { (rainy.0, rain_in(rainy.0)?) };
        let amount = falls.map_or(amount, |(_, strength)| amount.max(strength));
        if amount <= 0.0 {
            return None;
        }
        let rainy = (data, rainy.1);
        Some((amount, (!keeps && rainy != own).then_some(Lent { index, kind, own, rainy })))
    }

    /// Lends a type its rainy look; false when the title has written something else there.
    fn lend(&self, l: &Lent) -> bool {
        let (Some(data), Some(sky)) = (self.pointer(l.index, DATA_AT), self.word(l.index, SKY_AT)) else {
            return false;
        };
        let was = data.compare_exchange(l.own.0, l.rainy.0, Ordering::Relaxed, Ordering::Relaxed);
        if was.is_err_and(|now| now != l.rainy.0) {
            return false;
        }
        let sky = sky.compare_exchange(l.own.1, l.rainy.1, Ordering::Relaxed, Ordering::Relaxed);
        if sky.is_err_and(|now| now != l.rainy.1) {
            // Not half of it.
            if was.is_ok() {
                let _ = data.compare_exchange(l.rainy.0, l.own.0, Ordering::Relaxed, Ordering::Relaxed);
            }
            return false;
        }
        true
    }

    /// Gives a type its own look back, but for what the title wrote since. False while the type is not in the table
    /// (its count shrank): it is asked again.
    fn give_back(&self, l: &Lent) -> bool {
        if l.index >= self.count {
            return false;
        }
        // Another kind's record, or data that is gone: the table was made again.
        if self.kind(l.index) != Some(l.kind) || rain_in(l.own.0).is_none() {
            return true;
        }
        if let (Some(data), Some(sky)) = (self.pointer(l.index, DATA_AT), self.word(l.index, SKY_AT)) {
            let _ = data.compare_exchange(l.rainy.0, l.own.0, Ordering::Relaxed, Ordering::Relaxed);
            // (Not under data of the title's that is neither.)
            if data.load(Ordering::Relaxed) == l.own.0 {
                let _ = sky.compare_exchange(l.rainy.1, l.own.1, Ordering::Relaxed, Ordering::Relaxed);
            }
        }
        true
    }
}

/// How hard it rains in a type's data; none without data. `None` when it does not read.
fn rain_in(data: usize) -> Option<f32> {
    if data == 0 {
        return Some(0.0);
    }
    let rain = f32::from_bits(read_word(data.wrapping_add(DATA_RAIN_AT))?);
    rain.is_finite().then(|| rain.max(0.0))
}

pub(super) fn read_word(at: usize) -> Option<u32> {
    let mut word = [0; 4];
    (at >= 0x10000 && at.is_multiple_of(4) && mem::read(at, &mut word)).then(|| u32::from_le_bytes(word))
}

/// Whether `len` bytes at `at` are mapped and may be written.
fn writable(at: usize, len: usize) -> bool {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_READWRITE,
        PAGE_WRITECOPY, VirtualQuery,
    };
    let mut from = at;
    while from < at + len {
        // SAFETY: a plain structure of numbers and pointers.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: asks about an address, whatever is there.
        let known = unsafe { VirtualQuery(from as *const _, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) } != 0;
        let writes = matches!(
            info.Protect,
            PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY
        );
        if !known || info.State != MEM_COMMIT || !writes {
            return false;
        }
        from = info.BaseAddress as usize + info.RegionSize;
    }
    true
}

/// The weather there is, the one that comes and how far it has.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Blend {
    before: i32,
    coming: i32,
    part: f32,
}

impl Blend {
    fn only(index: i32) -> Self {
        Self { before: index, coming: -1, part: 0.0 }
    }
}

/// The title's place for the amount its scripts ask for, and the one it keeps that amount in while it shows a still
/// scene.
#[derive(Clone, Copy)]
struct Place<'a> {
    asked: &'a AtomicU32,
    kept: &'a AtomicU32,
}

/// The amount asked for here. A value is taken for the title's "none" when it is negative, for ours when it is the
/// one written here last, and for another's else.
struct Asked {
    none: u32,
    ours: Option<u32>,
}

impl Asked {
    /// Asks for `amount`, unless another has asked. Whether it is asked for.
    fn ask(&mut self, at: Place, amount: f32) -> bool {
        let now = at.asked.load(Ordering::Relaxed);
        if self.ours != Some(now) {
            self.ours = None;
            let value = f32::from_bits(now);
            if !value.is_finite() || value >= 0.0 {
                return false;
            }
            self.none = now;
        }
        let bits = amount.to_bits();
        if at.asked.compare_exchange(now, bits, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
            self.ours = Some(bits);
        }
        self.ours == Some(bits)
    }

    /// Asks for nothing any more, also where the title would put it back from.
    fn stop(&mut self, at: Place) {
        if let Some(ours) = self.ours.take() {
            for place in [at.asked, at.kept] {
                let _ = place.compare_exchange(ours, self.none, Ordering::Relaxed, Ordering::Relaxed);
            }
        }
    }
}

struct Rain {
    types: Option<Types>,
    seen: Option<Types>,
    lent: Vec<Lent>,
    asked: Asked,
    /// Whether clouds are to rain ([`super::ground`]), and the types whose clouds do by us.
    clouds: bool,
    named: Vec<Named>,
}

impl Rain {
    const fn new() -> Self {
        // (-1, the title's own "none".)
        let asked = Asked { none: 0xBF80_0000, ours: None };
        Self { types: None, seen: None, lent: Vec::new(), asked, clouds: false, named: Vec::new() }
    }

    /// One frame: the types there are, the weather (`None` where it is not free roam's), and whether drops may fall
    /// where the camera is. How hard it rains, if it does.
    fn step(&mut self, types: Option<Types>, blend: Option<Blend>, drops: bool, asked: Place) -> Option<f32> {
        let Some(types) = types else {
            // Not there for now: what was lent is given back when they are.
            self.asked.stop(asked);
            return None;
        };
        if self.types.is_some_and(|was| was.at != types.at) {
            self.lent.clear();
            self.named.clear();
        }
        self.types = Some(types);
        let plan = blend.and_then(|b| plan(&types, b, &self.lent, &self.named));
        let (amount, wanted) = plan.unwrap_or((0.0, [None; 2]));
        let wanted = || wanted.iter().flatten();
        self.lent.retain(|l| wanted().any(|w| w == l) || !types.give_back(l));
        for l in wanted() {
            if !types.lend(l) {
                // The title writes there itself: nothing of ours stays.
                self.lent.retain(|l| !types.give_back(l));
                self.name(&types, [None; 2]);
                self.asked.stop(asked);
                return None;
            }
            if !self.lent.contains(l) {
                self.lent.push(*l);
            }
        }
        let rains = blend.filter(|_| self.clouds && amount > 0.0);
        self.name(&types, rains.map_or([None; 2], |b| [types.clouds_of(b.before), types.clouds_of(b.coming)]));
        if amount > 0.0 && drops && self.asked.ask(asked, amount) {
            return Some(amount);
        }
        if amount <= 0.0 || !drops {
            self.asked.stop(asked);
        }
        None
    }

    /// Has these types name their modifiers, and no other.
    fn name(&mut self, types: &Types, wanted: [Option<Named>; 2]) {
        self.named.retain(|n| wanted.contains(&Some(*n)) || !types.unname(*n));
        for n in wanted.into_iter().flatten() {
            if types.name(n) && !self.named.contains(&n) {
                self.named.push(n);
            }
        }
    }
}

/// How hard it is to rain, and what each of the two types is to be lent. `None` where nothing is to fall, or
/// something does not read.
fn plan(types: &Types, blend: Blend, lent: &[Lent], named: &[Named]) -> Option<(f32, [Option<Lent>; 2])> {
    let (before, a) = types.rain_of(usize::try_from(blend.before).ok()?, lent, named)?;
    let (amount, b) = if blend.coming < 0 || blend.coming == blend.before {
        (before, None)
    } else {
        let (coming, b) = types.rain_of(blend.coming as usize, lent, named)?;
        let part = if blend.part.is_finite() { blend.part.clamp(0.0, 1.0) } else { 0.0 };
        (before + (coming - before) * part, b)
    };
    (amount > 0.0).then(|| (amount.min(1.0), [a, b]))
}

/// The places in the image, and what was said last.
struct Title {
    base: usize,
    state: WeatherState,
    rain: RainPlaces,
}

static TITLE: OnceLock<Title> = OnceLock::new();
static RAIN_NOW: Mutex<(Rain, Said)> = Mutex::new((Rain::new(), Said { what: What::Dry, at: None }));

/// Where the image at `base` keeps its weather, and whether the clouds are to rain too. Before the hook that calls
/// [`after_update`].
pub fn prepare(table: &Weather, base: usize, clouds: bool) {
    RAIN_NOW.lock().unwrap_or_else(|e| e.into_inner()).0.clouds = clouds;
    let _ = TITLE.set(Title { base, state: table.state, rain: table.rain });
}

impl Title {
    /// # Safety
    /// `at` is where the image has an aligned word of data.
    unsafe fn word(&self, at: usize) -> u32 {
        // SAFETY: by the caller.
        unsafe { ((self.base + at) as *const u32).read_volatile() }
    }

    /// # Safety
    /// As [`Self::word`], for a float.
    unsafe fn float(&self, at: usize) -> f32 {
        // SAFETY: by the caller.
        f32::from_bits(unsafe { self.word(at) })
    }

    /// # Safety
    /// As [`Self::word`], for a pointer.
    unsafe fn pointer(&self, at: usize) -> usize {
        // SAFETY: by the caller.
        unsafe { ((self.base + at) as *const usize).read_volatile() }
    }

    /// The weather there is.
    ///
    /// # Safety
    /// The table's places are this image's.
    unsafe fn blend(&self) -> Blend {
        let s = &self.state;
        // SAFETY: the places of this image, by the caller.
        unsafe {
            // What is put in the place of the schedule's, by a script or by the player's menu.
            for only in [self.word(s.instead) as i32, self.word(s.held) as i32] {
                if only >= 0 {
                    return Blend::only(only);
                }
            }
            Blend {
                before: self.word(s.before) as i32,
                coming: self.word(s.coming) as i32,
                part: self.float(s.blend),
            }
        }
    }

    /// What the title found by itself, for the log.
    ///
    /// # Safety
    /// The table's places are this image's.
    unsafe fn found(&self) -> String {
        let r = &self.rain;
        // SAFETY: the places of this image, by the caller; the grids are its data, written by a copy of the title's.
        unsafe {
            let grids = std::slice::from_raw_parts((self.base + r.clouds) as *const [AtomicU32; 2], 2 * RainPlaces::CELLS);
            let (mut raining, mut most, mut filled) = (0, 0, 0);
            for cell in grids {
                let word = cell[0].load(Ordering::Relaxed);
                let rain = word.to_le_bytes()[RainPlaces::CELL_RAIN];
                raining += usize::from(rain != 0);
                most = most.max(rain);
                filled += usize::from(word != 0 || cell[1].load(Ordering::Relaxed) != 0);
            }
            format!(
                "time cycle's rain {:.2}, what stops it {:.2} {:.2}, taken from the clouds' grid: {} ({filled} of {} cells \
                 filled, {raining} rain, the most {most}/255); at the camera {:.2}",
                self.float(r.cycle),
                self.float(r.stops[0]),
                self.float(r.stops[1]),
                if self.float(r.from_clouds) != 0.0 { "yes" } else { "no" },
                grids.len(),
                self.float(r.level),
            )
        }
    }
}

/// Who has the weather, where it is not free roam's: a mission, or an atmosphere a mission or a cutscene asks for.
///
/// # Safety
/// `s` is of the image mapped at `base`.
pub(super) unsafe fn taken(base: usize, s: &WeatherState) -> Option<&'static str> {
    // SAFETY: the places of this image, by the caller.
    unsafe {
        if ((base + s.on_mission) as *const u8).read_volatile() != 0 {
            return Some("a mission has the weather");
        }
        let atmospheres = ((base + s.atmospheres) as *const usize).read_volatile();
        let asked = atmospheres != 0 && read_word(atmospheres.wrapping_add(4)) != Some(0);
        asked.then_some("an atmosphere of a mission or a cutscene is asked for")
    }
}

/// What the log says: at each change, and once more when the rain has settled.
struct Said {
    what: What,
    at: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Dry,
    /// Asked for: under these two types, so many of them lent the look of rain.
    Falls(i32, i32, usize),
    /// A weather of a wet kind, and nothing asked for: why.
    Not(&'static str),
}

impl What {
    fn now(falls: bool, blend: Blend, types: &Types, lent: usize, taken: Option<&'static str>, theirs: bool) -> Self {
        if falls {
            Self::Falls(blend.before, blend.coming, lent)
        } else if !types.is_wet(blend.before) && !types.is_wet(blend.coming) {
            Self::Dry
        } else if let Some(who) = taken {
            Self::Not(who)
        } else if theirs {
            Self::Not("a script or a host asks for an amount of its own")
        } else {
            Self::Not("the type says nothing falls, or its data does not read")
        }
    }
}

/// How long after a change what the title shows is said again.
const SETTLED: Duration = Duration::from_secs(10);

/// One frame of the title's weather, right after its own update. How hard it was asked to rain, if it was.
///
/// # Safety
/// On the title's weather thread.
pub unsafe fn after_update() -> Option<f32> {
    let title = TITLE.get()?;
    let mut now = RAIN_NOW.lock().unwrap_or_else(|e| e.into_inner());
    let (rain, said) = &mut *now;
    // SAFETY: the places of this exact image, mapped and its thread's (the caller).
    let (taken, blend, types, drops, asked) = unsafe {
        let at = title.pointer(title.state.types);
        let types = Types::new(at, title.word(title.state.types_count) as usize, &mut rain.seen);
        let camera = title.pointer(title.rain.camera);
        let drops = camera == 0 || read_word(camera) != Some(title.rain.camera_dry);
        let place = |at: usize| AtomicU32::from_ptr((title.base + at) as *mut u32);
        let asked = Place { asked: place(title.rain.asked), kept: place(title.rain.asked_kept) };
        (taken(title.base, &title.state), title.blend(), types, drops, asked)
    };
    let amount = rain.step(types, Some(blend).filter(|_| taken.is_none()), drops, asked);
    let (Some(types), true) = (types, drops) else { return amount };
    let theirs = f32::from_bits(asked.asked.load(Ordering::Relaxed)) >= 0.0;
    let what = What::now(amount.is_some(), blend, &types, rain.lent.len(), taken, theirs);
    let settled = said.at.is_some_and(|at| at.elapsed() >= SETTLED);
    if what == said.what && !settled {
        return amount;
    }
    let changed = what != said.what;
    said.what = what;
    said.at = (changed && amount.is_some()).then(Instant::now);
    let name = |index: i32| match usize::try_from(index).ok().and_then(|i| types.kind(i)) {
        Some(kind) => crate::game_actions::WEATHER_NAMES
            .iter()
            .find(|n| hash(n) == kind)
            .map_or_else(|| format!("{index} ({kind:08x})"), |n| format!("{index} ({n})")),
        None => "none".to_owned(),
    };
    let weather = format!("weather {} -> {} at {:.2}", name(blend.before), name(blend.coming), blend.part);
    match what {
        What::Falls(..) => {
            // SAFETY: as above.
            let found = unsafe { title.found() };
            tracing::info!(
                "rain: falls at {:.2} under {weather}{}, {} lent the look of rain, {} the clouds that rain; by itself \
                 the title found: {found} (LEONIDA_RAIN_FIX)",
                amount.unwrap_or(0.0),
                if changed { "" } else { ", settled" },
                rain.lent.len(),
                rain.named.len(),
            );
        }
        What::Not(why) => tracing::info!("rain: none asked for under {weather}: {why} (LEONIDA_RAIN_FIX)"),
        What::Dry => tracing::info!("rain: given back, a dry weather ({weather})"),
    }
    amount
}

#[cfg(test)]
mod tests {
    use super::*;

    const TYPES: usize = 20;
    /// Two types of the schedule, both showers with dry data, and one of a dry kind.
    const FIRST: i32 = 17;
    const SECOND: i32 = 18;
    const FAIR: i32 = 19;
    const HIGH: u32 = hash("w_mod_atmos_hipr");

    /// The title's types as the module reads them, with real addresses: the kinds under their names, the wet ones
    /// with data that rains.
    struct World {
        records: Box<[AtomicUsize; TYPES * RECORD / 8]>,
        wet: Box<[AtomicU32; 8]>,
        dry: Box<[AtomicU32; 8]>,
        kinds: Box<[AtomicU32; 2]>,
        asked: AtomicU32,
        kept: AtomicU32,
        rain: Rain,
    }

    impl World {
        fn new() -> Self {
            let none = (-1.0f32).to_bits();
            let world = Self {
                records: Box::new([const { AtomicUsize::new(0) }; TYPES * RECORD / 8]),
                wet: Box::new(std::array::from_fn(|_| AtomicU32::new(0.6f32.to_bits()))),
                dry: Box::new(std::array::from_fn(|_| AtomicU32::new(0))),
                kinds: Box::new([AtomicU32::new(SHOWER), AtomicU32::new(hash("sunny"))]),
                asked: AtomicU32::new(none),
                kept: AtomicU32::new(none),
                rain: Rain::new(),
            };
            world.fill();
            world
        }

        /// The records as the title makes them.
        fn fill(&self) {
            let names = ["sunny", "clouds", "fog", "misty", "overcast", "smog", "overcastdark"];
            for i in 0..TYPES {
                self.types().word(i, 0).unwrap().store(1000 + i as u32, Ordering::Relaxed);
                self.set(i as i32, self.dry_data(), 0);
            }
            for (i, name) in names.iter().enumerate() {
                self.types().word(i, 0).unwrap().store(hash(name), Ordering::Relaxed);
            }
            for (i, kind) in [(7, DRIZZLE), (8, RAIN), (9, hash("thunder")), (10, THUNDERSTORM), (11, HURRICANE), (12, SHOWER)] {
                self.types().word(i, 0).unwrap().store(kind, Ordering::Relaxed);
                if i != 9 {
                    self.set(i as i32, self.wet.as_ptr() as usize, 100 + i as u32);
                }
            }
            for (i, kind) in [(FIRST, 0), (SECOND, 0), (FAIR, 1)] {
                let kind = &self.kinds[kind] as *const AtomicU32 as usize;
                self.types().pointer(i as usize, KIND_AT).unwrap().store(kind, Ordering::Relaxed);
                self.set(i, self.dry_data(), HIGH);
            }
        }

        fn types(&self) -> Types {
            Types { at: self.records.as_ptr() as usize, count: TYPES }
        }

        fn dry_data(&self) -> usize {
            self.dry.as_ptr() as usize
        }

        fn look(&self, index: i32) -> Look {
            self.types().look(index as usize).unwrap()
        }

        fn set(&self, index: i32, data: usize, sky: u32) {
            self.types().pointer(index as usize, DATA_AT).unwrap().store(data, Ordering::Relaxed);
            self.types().word(index as usize, SKY_AT).unwrap().store(sky, Ordering::Relaxed);
        }

        fn modifier(&self, index: i32, name: &str) {
            self.types().word(index as usize, SKY_AT + 8).unwrap().store(hash(name), Ordering::Relaxed);
        }

        fn step_with(&mut self, types: Option<Types>, blend: Option<Blend>, drops: bool) -> Option<f32> {
            self.rain.step(types, blend, drops, Place { asked: &self.asked, kept: &self.kept })
        }

        fn step(&mut self, blend: Option<Blend>) -> Option<f32> {
            self.step_with(Some(self.types()), blend, true)
        }

        fn asked(&self) -> f32 {
            f32::from_bits(self.asked.load(Ordering::Relaxed))
        }
    }

    fn near(a: Option<f32>, b: f32) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-6)
    }

    #[test]
    fn hashes_are_the_ones_the_title_s_types_have() {
        assert_eq!((RAIN, SHOWER, DRIZZLE), (0x54A6_9840, 0xE726_79D5, 0x995C_7F44));
        for name in ["rain", "am_thunder_storm", "w_mod_precip_100_heavyrain"] {
            assert_eq!(hash(name), crate::game_actions::joaat(name));
        }
        for (kind, base, _) in WET {
            assert!(WET.iter().any(|w| (w.0, w.1, w.2) == (base, base, false)), "{kind:08x}'s base is its own");
        }
        let mut seen: Vec<u32> = PRECIPITATION.iter().map(|p| p.0).chain(WET.iter().map(|w| w.0)).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), PRECIPITATION.len() + WET.len());
    }

    #[test]
    fn a_shower_rains_as_its_modifier_says_and_dry_thunder_stays_dry() {
        let shower = |falls| wet(SHOWER, falls).unwrap().0;
        assert_eq!(shower(None), SHOWER);
        assert_eq!(shower(Some((Family::Rain, 1.0))), RAIN);
        assert_eq!(shower(Some((Family::Rain, 0.4))), DRIZZLE);
        assert_eq!(shower(Some((Family::Rain, 0.2))), SHOWER);
        assert_eq!(shower(Some((Family::Heavy, 0.6))), THUNDERSTORM);
        assert_eq!(shower(Some((Family::Heavy, 0.4))), RAIN);
        assert_eq!(shower(Some((Family::Drizzle, 1.0))), SHOWER);
        assert_eq!(wet(DRIZZLE, Some((Family::Heavy, 1.0))), Some((DRIZZLE, false)));
        let thunder = hash("thunder");
        assert_eq!(wet(thunder, None), Some((RAIN, true)));
        assert_eq!(wet(thunder, Some((Family::None, 0.0))), None);
        assert_eq!(wet(hash("sunny"), None), None);
    }

    /// The title's own RAIN, called for by name: its data rains and nothing fell. Nothing of it is changed.
    #[test]
    fn the_title_s_own_rain_only_has_its_drops_asked_for() {
        let mut w = World::new();
        let before = w.look(8);
        assert!(near(w.step(Some(Blend::only(8))), 0.6));
        assert_eq!((w.look(8), w.asked()), (before, 0.6));
        assert!(w.rain.lent.is_empty());
        assert_eq!(w.step(Some(Blend::only(0))), None);
        assert_eq!((w.look(8), w.asked()), (before, -1.0));
    }

    #[test]
    fn thunder_keeps_its_sky_and_its_lightning_and_gets_the_drops() {
        let mut w = World::new();
        let before = w.look(9);
        assert!(near(w.step(Some(Blend::only(9))), 0.6));
        assert_eq!(w.look(9), before);
        w.modifier(9, "w_mod_precip_0");
        assert_eq!(w.step(Some(Blend::only(9))), None);
        assert_eq!(w.asked(), -1.0);
    }

    #[test]
    fn a_wet_type_with_dry_data_is_lent_the_look_of_rain_and_gets_its_own_back() {
        for end in [Some(Blend::only(FAIR)), None] {
            let mut w = World::new();
            w.modifier(FIRST, "w_mod_precip_100_rain");
            let (own, other) = (w.look(FIRST), w.look(SECOND));
            assert!(near(w.step(Some(Blend::only(FIRST))), 1.0), "the modifier names more than the data");
            assert_eq!(w.look(FIRST), w.look(8));
            assert_eq!((w.look(SECOND), w.asked()), (other, 1.0));
            // Again and again: the same.
            assert!(near(w.step(Some(Blend::only(FIRST))), 1.0));
            assert_eq!(w.rain.lent.len(), 1);
            assert_eq!(w.step(end), None);
            assert_eq!((w.look(FIRST), w.asked()), (own, -1.0));
            assert!(w.rain.lent.is_empty());
        }
    }

    #[test]
    fn the_drops_follow_one_weather_becoming_the_other() {
        let mut w = World::new();
        let to = |coming, part| Some(Blend { before: FIRST, coming, part });
        assert!(near(w.step(to(FAIR, 0.0)), 0.6));
        assert!(near(w.step(to(FAIR, 0.5)), 0.3));
        assert_eq!(w.look(FAIR).0, w.dry_data(), "a dry kind keeps its data");
        assert_eq!(w.step(to(FAIR, 1.0)), None);
        assert_eq!(w.look(FIRST), (w.dry_data(), HIGH));
        assert!(near(w.step(to(SECOND, 0.5)), 0.6));
        assert_eq!((w.look(FIRST), w.look(SECOND)), (w.look(12), w.look(12)));
        // What does not read as a part of the way is its beginning; what is no type is no weather.
        assert!(near(w.step(to(FAIR, f32::NAN)), 0.6));
        assert_eq!(w.step(to(TYPES as i32, 0.5)), None);
        assert_eq!((w.look(FIRST), w.asked()), ((w.dry_data(), HIGH), -1.0));
    }

    #[test]
    fn more_rain_than_the_effect_takes_is_all_it_takes() {
        let mut w = World::new();
        w.wet[DATA_RAIN_AT / 4].store(1.5f32.to_bits(), Ordering::Relaxed);
        assert!(near(w.step(Some(Blend::only(8))), 1.0));
    }

    #[test]
    fn what_the_title_writes_itself_is_left() {
        let mut w = World::new();
        let own = w.look(FIRST);
        w.step(Some(Blend::only(FIRST)));
        // Its data put back alone, in the middle of a change: ours again, and all of it goes back.
        w.set(FIRST, own.0, w.look(FIRST).1);
        assert!(near(w.step(Some(Blend::only(FIRST))), 0.6));
        assert_eq!(w.look(FIRST), w.look(12));
        w.step(None);
        assert_eq!(w.look(FIRST), own);
        // Another sky: it is the title's, and the type's own from then on.
        w.step(Some(Blend::only(FIRST)));
        w.set(FIRST, own.0, 0x1234_5678);
        w.step(Some(Blend::only(FIRST)));
        w.step(None);
        assert_eq!(w.look(FIRST), (own.0, 0x1234_5678));
        // Other data, under our sky: neither is touched any more.
        w.step(Some(Blend::only(FIRST)));
        let theirs = &w.dry[1] as *const AtomicU32 as usize;
        w.set(FIRST, theirs, w.look(FIRST).1);
        w.step(None);
        assert_eq!(w.look(FIRST).0, theirs);
    }

    #[test]
    fn rain_asked_for_by_another_is_theirs() {
        let mut w = World::new();
        for theirs in [0.25f32, f32::INFINITY, f32::NAN] {
            w.asked.store(theirs.to_bits(), Ordering::Relaxed);
            assert_eq!(w.step(Some(Blend::only(8))), None);
            assert_eq!(w.step(None), None);
            assert_eq!(w.asked.load(Ordering::Relaxed), theirs.to_bits());
        }
        w.asked.store((-1.0f32).to_bits(), Ordering::Relaxed);
        assert!(near(w.step(Some(Blend::only(8))), 0.6));
        // A script asks while ours falls, then for none.
        w.asked.store(0.1f32.to_bits(), Ordering::Relaxed);
        assert_eq!(w.step(Some(Blend::only(8))), None);
        assert_eq!(w.asked(), 0.1);
        w.asked.store((-1.0f32).to_bits(), Ordering::Relaxed);
        assert!(near(w.step(Some(Blend::only(8))), 0.6));
        // Dry again, a mission asks for what ours was: it is not taken for ours.
        assert_eq!(w.step(None), None);
        w.asked.store(0.6f32.to_bits(), Ordering::Relaxed);
        assert_eq!(w.step(None), None);
        assert_eq!(w.asked(), 0.6);
    }

    #[test]
    fn the_log_says_why_nothing_falls_under_a_wet_weather() {
        let w = World::new();
        let (types, wet, dry) = (w.types(), Blend::only(8), Blend::only(FAIR));
        let mission = Some("a mission");
        assert_eq!(What::now(true, wet, &types, 1, None, true), What::Falls(8, -1, 1));
        assert_eq!(What::now(false, dry, &types, 0, None, false), What::Dry);
        assert_eq!(What::now(false, dry, &types, 0, mission, true), What::Dry, "nothing to say of a dry weather");
        assert_eq!(What::now(false, wet, &types, 0, mission, true), What::Not("a mission"));
        let why = |theirs| What::now(false, Blend { before: FAIR, coming: FIRST, part: 0.5 }, &types, 0, None, theirs);
        assert!(matches!((why(true), why(false)), (What::Not(a), What::Not(b)) if a != b));
        assert!(!types.is_wet(-1) && !types.is_wet(TYPES as i32));
    }

    /// The title's plain RAIN names no modifier: it is lent the season's while it rains, and no other type is.
    #[test]
    fn the_clouds_of_a_plain_type_rain_as_the_season_s_do() {
        let named = |w: &World, i: i32| w.types().word(i as usize, FALLS_AT).unwrap().load(Ordering::Relaxed);
        for (kind, name) in [(7, "60_drizzle"), (8, "100_rain"), (9, "60_rain"), (10, "60_rain"), (11, "100_heavyrain"), (12, "100_rain")] {
            let mut w = World::new();
            assert!(near(w.step(Some(Blend::only(kind))), 0.6));
            assert_eq!(named(&w, kind), 0, "not unless the ground is to get wet");
            w.rain.clouds = true;
            for _ in 0..2 {
                assert!(near(w.step(Some(Blend::only(kind))), 0.6), "the drops do not follow what is lent");
                assert_eq!(named(&w, kind), hash(&format!("w_mod_precip_{name}")));
            }
            assert_eq!(w.rain.named.len(), 1);
            // Under water the clouds go on raining; a mission, or a dry weather, has the type as it was.
            w.step_with(Some(w.types()), Some(Blend::only(kind)), false);
            assert_ne!(named(&w, kind), 0);
            w.step(if kind == 8 { None } else { Some(Blend::only(0)) });
            assert_eq!((named(&w, kind), w.rain.named.len()), (0, 0));
        }
    }

    #[test]
    fn a_modifier_the_title_names_is_never_ours_to_change() {
        let mut w = World::new();
        w.rain.clouds = true;
        let at = |w: &World, i: i32| w.types().word(i as usize, FALLS_AT).unwrap().load(Ordering::Relaxed);
        let set = |w: &World, i: i32, m: u32| w.types().word(i as usize, FALLS_AT).unwrap().store(m, Ordering::Relaxed);
        // The season's own names what it names, or nothing.
        w.step(Some(Blend { before: FIRST, coming: 8, part: 0.5 }));
        assert_eq!((at(&w, FIRST), at(&w, 8)), (0, hash("w_mod_precip_100_rain")));
        // Another is written over ours: it stays, also when the rain is over.
        set(&w, 8, 0x1234_5678);
        w.step(Some(Blend::only(8)));
        w.step(None);
        assert_eq!((at(&w, 8), w.rain.named.len()), (0x1234_5678, 0));
        // The table made again in the same place: lent again.
        set(&w, 8, 0);
        w.step(Some(Blend::only(8)));
        set(&w, 8, 0);
        w.step(Some(Blend::only(8)));
        assert_ne!(at(&w, 8), 0);
        w.step(None);
        assert_eq!(at(&w, 8), 0);
    }

    /// The title keeps what was asked for while it shows a still scene, and would put ours back for good.
    #[test]
    fn a_still_scene_does_not_bring_ours_back() {
        let mut w = World::new();
        w.step(Some(Blend::only(8)));
        w.kept.store(w.asked.load(Ordering::Relaxed), Ordering::Relaxed);
        w.step(None);
        assert_eq!(f32::from_bits(w.kept.load(Ordering::Relaxed)), -1.0);
    }

    #[test]
    fn no_drops_where_the_title_makes_none_of_its_own() {
        let mut w = World::new();
        w.step(Some(Blend::only(FIRST)));
        assert_eq!(w.step_with(Some(w.types()), Some(Blend::only(FIRST)), false), None);
        assert_eq!((w.look(FIRST), w.asked()), (w.look(12), -1.0), "the sky stays");
    }

    #[test]
    fn a_table_made_again_or_gone_for_a_while_is_never_written_wrongly() {
        let mut w = World::new();
        let own = w.look(FIRST);
        w.step(Some(Blend::only(FIRST)));
        // Gone for a frame: the drops stop, the look goes back once it is there.
        assert_eq!(w.step_with(None, Some(Blend::only(FIRST)), true), None);
        assert_eq!(w.asked(), -1.0);
        w.step(None);
        assert_eq!(w.look(FIRST), own);
        // Shorter for a frame: what is past its end is kept in mind.
        w.step(Some(Blend::only(SECOND)));
        let short = Types { count: SECOND as usize, ..w.types() };
        w.step_with(Some(short), None, true);
        assert_eq!(w.look(SECOND), w.look(12));
        w.step(None);
        assert_eq!(w.look(SECOND), own);
        // Made again in the same place: the new records are read as they are.
        w.step(Some(Blend::only(FIRST)));
        w.fill();
        assert!(near(w.step(Some(Blend::only(FIRST))), 0.6));
        w.step(None);
        assert_eq!(w.look(FIRST), own);
        // Another table: nothing of the first one is written into it.
        w.step(Some(Blend::only(FIRST)));
        let other = World::new();
        w.step_with(Some(other.types()), None, true);
        assert_eq!(other.look(FIRST), (other.dry_data(), HIGH));
        assert!(w.rain.lent.is_empty());
    }

    #[test]
    fn data_that_does_not_read_changes_nothing() {
        for index in [12, SECOND] {
            let mut w = World::new();
            let own = w.look(FIRST);
            w.set(index, usize::MAX - 3, 0);
            let blend = Blend { before: FIRST, coming: SECOND, part: 0.5 };
            assert_eq!(w.step(Some(blend)), None);
            assert_eq!((w.look(FIRST), w.asked()), (own, -1.0));
        }
    }

    #[test]
    fn a_table_is_taken_only_where_it_can_be() {
        let w = World::new();
        let (at, mut seen) = (w.types().at, None);
        assert_eq!(Types::new(at, TYPES, &mut seen), Some(w.types()));
        assert_eq!(seen, Some(w.types()));
        for (at, count) in [(0, TYPES), (at + 4, TYPES), (at, KINDS - 1), (at, MOST_TYPES + 1), (0x7FF0_0000_0000, TYPES)] {
            assert_eq!(Types::new(at, count, &mut seen), None, "{at:#x} {count}");
        }
        // Mapped and not to be written: the program's own code.
        let code = (hash as *const () as usize).next_multiple_of(8);
        assert_eq!(Types::new(code, KINDS, &mut None), None);
    }
}
