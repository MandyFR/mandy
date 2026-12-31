//! The ground gets wet while it rains in free roam (`LEONIDA_WET_GROUND`, on by default).
//!
//! The ground's wetness on screen does not come from the drops ([`super::rain`]). The card keeps a
//! map of it, 32 km around the camera, wetter each frame where the *clouds* rain and drier
//! everywhere; what draws the ground reads the map, holds it between two limits of the time
//! cycle's and takes it away under a roof. How much of the clouds rains is a value of the time
//! cycle's too, 0 in every weather's own: the season's types get theirs from the precipitation
//! modifier each of them names. The title's plain types (its RAIN, which a menu or a script calls
//! for by name) name none, so that drops asked for fell on ground that stayed dry, however long.
//!
//! Two things put that right:
//!
//! - [`super::rain`] lends such a type the modifier the season's types of its kind have, while it
//!   rains under it: the clouds then rain, and the map, the puddles, the far curtains of rain and
//!   the mist under them are worked out by the title as in its own rain;
//! - where drops fall and no cloud above the camera rains all the same (what the title reads back
//!   of its clouds says so), the lower of the limits is lent, the title's own way to keep ground
//!   wet whatever the map says (its fog and its drizzle do so at night). It rises and goes down
//!   here, at the paces of the season's rain, and shelter under roofs and bridges stays the
//!   title's.
//!
//! Nothing is lent in a mission or in a cutscene, nor once the ground is dry: the limits are then
//! the title's again. An amount a script asks for (or a host, in a game played together) is not
//! gone past.
//!
//! What the title has by itself is said in the log at each change and once a minute.

use std::sync::atomic::{AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use leonida_game::hooks::{GroundPlaces, RainPlaces, Weather, WeatherState};

use super::rain;

/// Under this it does not rain.
const RAINS: f32 = 0.01;
/// What the season's rain wets dry ground by in a second, and fills the puddles by, at its
/// hardest. A lighter one takes longer.
const WETS: f32 = 0.2;
const FILLS: f32 = 0.05;
/// What wet ground dries by in a second and puddles empty by, under every weather that is dry.
const DRIES: f32 = 0.01;
/// The longest step between two updates: longer, the title was stopped.
const LONGEST: f32 = 0.1;

/// What is over the ground.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sky {
    /// Drops fall this hard, 0 to 1, and no cloud here rains.
    Rains(f32),
    /// The clouds rain: the title wets the ground.
    Theirs,
    Dry,
    /// The camera is under water, where the title makes no rain: not known.
    Hidden,
}

/// How wet the ground is, and how full its puddles, 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Amounts {
    wet: f32,
    puddles: f32,
}

impl Amounts {
    /// `dt` seconds later. As the title's map does, they rise to the most under any rain, however
    /// light. `asked` are a script's own amounts, where it has any: ends that are not gone past.
    fn step(self, sky: Sky, asked: [Option<f32>; 2], dt: f32) -> Self {
        let (end, rain): (f32, f32) = match sky {
            Sky::Rains(rain) => (1.0, rain.clamp(0.1, 1.0)),
            Sky::Theirs | Sky::Dry => (0.0, 0.0),
            Sky::Hidden => return self,
        };
        let dt = if dt.is_finite() { dt.clamp(0.0, LONGEST) } else { 0.0 };
        let held = |asked: Option<f32>| asked.map_or(end, |a| end.min(a));
        let to = |now: f32, end: f32, up: f32| {
            if now < end { (now + up * rain * dt).min(end) } else { (now - DRIES * dt).max(end) }
        };
        let wet = to(self.wet, held(asked[0]), WETS);
        // Puddles form on ground that is wet already.
        let full = held(asked[1]);
        let full = if self.puddles < full { full.min(wet).max(self.puddles) } else { full };
        Self { wet, puddles: to(self.puddles, full, FILLS) }
    }

    fn is_dry(self) -> bool {
        self.wet <= 0.0 && self.puddles <= 0.0
    }
}

/// A place of the title's an amount is lent in: what it had there, and what was written last.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Lent {
    own: f32,
    ours: Option<u32>,
}

impl Lent {
    /// Takes what is there for the title's, unless it is ours.
    fn look(&mut self, at: &AtomicU32) {
        let now = at.load(Ordering::Relaxed);
        if self.ours != Some(now) {
            self.ours = None;
            self.own = f32::from_bits(now);
        }
    }

    /// Lends `amount`; the title's own stays where it is no less. A value that is no number is
    /// left alone.
    fn at_least(&mut self, at: &AtomicU32, amount: f32) {
        self.look(at);
        if self.own.is_finite() && self.own < amount {
            at.store(amount.to_bits(), Ordering::Relaxed);
            self.ours = Some(amount.to_bits());
        } else {
            self.give_back(at);
        }
    }

    fn give_back(&mut self, at: &AtomicU32) {
        self.look(at);
        if let Some(ours) = self.ours.take() {
            let _ = at.compare_exchange(ours, self.own.to_bits(), Ordering::Relaxed, Ordering::Relaxed);
        }
    }
}

/// The amounts, and the four limits they are lent as: the least and the most wet, the least and the
/// most of the puddles.
struct Ground {
    amounts: Amounts,
    limits: [Lent; 4],
    /// Whether they may be lent now: free roam's weather.
    free: bool,
}

impl Ground {
    const fn new() -> Self {
        Self { amounts: Amounts { wet: 0.0, puddles: 0.0 }, limits: [Lent { own: 0.0, ours: None }; 4], free: false }
    }

    /// Lends the limits, or gives them back.
    fn lend(&mut self, limits: [&AtomicU32; 4]) {
        let Amounts { wet, puddles } = self.amounts;
        for ((lent, place), amount) in self.limits.iter_mut().zip(limits).zip([wet, wet, puddles, puddles]) {
            if self.free && amount > 0.0 {
                lent.at_least(place, amount);
            } else {
                lent.give_back(place);
            }
        }
    }
}

struct Title {
    base: usize,
    state: WeatherState,
    rain: RainPlaces,
    ground: GroundPlaces,
}

struct Now {
    ground: Ground,
    before: Option<Instant>,
    said: Said,
}

static TITLE: OnceLock<Title> = OnceLock::new();
static NOW: Mutex<Now> = Mutex::new(Now { ground: Ground::new(), before: None, said: Said { what: What::Dry, at: None } });
/// The title's copy of the time cycle's values as it was.
static HAND_OVER: AtomicUsize = AtomicUsize::new(0);

/// How many cells of the title's grids of the clouds, of those over the camera, have rain. The grids are 16 by 16 cells
/// of 16 m and 4 high, the camera in the middle: 32 m to each side of it are looked at.
fn rain_overhead(grids: &[[AtomicU32; 2]]) -> usize {
    let middle = |at: usize| (6..10).contains(&(at % 16));
    let over = grids.iter().enumerate().filter(|(i, _)| middle(*i) && middle(i / 16));
    over.filter(|(_, cell)| cell[0].load(Ordering::Relaxed).to_le_bytes()[RainPlaces::CELL_RAIN] != 0).count()
}

impl Title {
    fn float(&self, at: usize) -> f32 {
        f32::from_bits(self.word(at).load(Ordering::Relaxed))
    }

    fn word(&self, at: usize) -> &AtomicU32 {
        // SAFETY: `install` was given the table of the image mapped at `base`: `at` is one of its aligned words of
        // data, which stays mapped as long as the process.
        unsafe { AtomicU32::from_ptr((self.base + at) as *mut u32) }
    }

    fn limits(&self) -> [&AtomicU32; 4] {
        self.ground.limits.map(|at| self.word(at))
    }

    fn clouds(&self) -> &[[AtomicU32; 2]] {
        // SAFETY: as above: the grids are data of the image, 8 bytes a cell, written by a copy of the title's.
        unsafe { std::slice::from_raw_parts((self.base + self.rain.clouds) as *const [AtomicU32; 2], 2 * RainPlaces::CELLS) }
    }

    /// What the title has by itself, for the log.
    fn found(&self, ground: &Ground, overhead: usize) -> String {
        let [wet_least, wet_most, puddles_least, puddles_most] = ground.limits.map(|l| l.own);
        let [wet, puddles] = self.ground.kept.map(|at| self.float(at));
        let paces: Vec<_> = self.ground.map[1..].iter().map(|&at| format!("{:.3}", self.float(at))).collect();
        format!(
            "limits {wet_least:.2} to {wet_most:.2}, puddles {puddles_least:.2} to {puddles_most:.2}; {:.2} of its clouds \
             rains, {overhead} of the {} cells over the camera do; the map's paces {}; the processor's amounts {wet:.2} \
             {puddles:.2}",
            self.float(self.ground.map[0]),
            2 * RainPlaces::CELLS / 16,
            paces.join(" "),
        )
    }
}

/// Where the image at `base` keeps what wets the ground, and the hook of its copy of the time cycle's values. Before
/// the hook that calls [`after_update`].
///
/// # Safety
/// `table` is for the image mapped at `base`, no code of which runs yet.
pub unsafe fn install(table: &Weather, base: usize) -> Result<(), leonida_loader::DetourError> {
    let f = &table.ground.handed_over;
    // SAFETY: by the caller; the entry is compared by the call and the replacement has the function's signature.
    unsafe {
        leonida_loader::detour(base + f.rva, &f.entry, f.rip_relative, handed_over as *const () as usize, &HAND_OVER)
    }?;
    let _ = TITLE.set(Title { base, state: table.state, rain: table.rain, ground: table.ground });
    Ok(())
}

/// In place of the title's copy of the time cycle's values to those the frame is drawn with. The time cycle has been
/// worked out anew since the last one: the limits are lent here.
extern "system" fn handed_over() {
    if let Some(title) = TITLE.get() {
        NOW.lock().unwrap_or_else(|e| e.into_inner()).ground.lend(title.limits());
    }
    // SAFETY: the detour stored the function, which takes nothing and gives nothing, before the first call.
    let copy: extern "system" fn() = unsafe { std::mem::transmute(HAND_OVER.load(Ordering::Acquire)) };
    copy();
}

/// What the log says: at each change, once more when it has settled, then once a minute.
struct Said {
    what: What,
    at: Option<(Instant, Duration)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Dry,
    /// The clouds rain and the title wets the ground.
    Theirs,
    GetsWet,
    Dries,
    /// Wet, and another has the weather.
    Left(&'static str),
}

impl What {
    fn now(sky: Sky, taken: Option<&'static str>, dry: bool) -> Option<Self> {
        Some(match (taken, sky) {
            (_, Sky::Hidden) => return None,
            (Some(who), _) if !dry => Self::Left(who),
            (Some(_), _) => Self::Dry,
            (None, Sky::Theirs) => Self::Theirs,
            (None, Sky::Rains(_)) => Self::GetsWet,
            (None, Sky::Dry) => if dry { Self::Dry } else { Self::Dries },
        })
    }
}

const SETTLED: Duration = Duration::from_secs(10);
const AGAIN: Duration = Duration::from_secs(60);

/// Whether drops fell at the title's last look at its weather: 1 no, 2 yes, 0 before the first.
static FALLS: AtomicU8 = AtomicU8::new(0);

fn falls_now(falls: Option<f32>) {
    FALLS.store(1 + u8::from(falls.is_some()), Ordering::Relaxed);
}

/// Where the title keeps how hard it rains at the camera, for whoever has nothing of this in place (0: not known).
static LEVEL: AtomicUsize = AtomicUsize::new(0);

/// Tells [`drops_fall`] where to look when this is switched off, or another sees to the weather.
///
/// # Safety
/// `table` is that of the image mapped at `base` for good.
#[allow(dead_code)]
pub unsafe fn look_at(table: &Weather, base: usize) {
    LEVEL.store(base + table.rain.level, Ordering::Release);
}

/// Whether drops of rain fall; none: not known. By what this found last, or else by the title's own value.
/// (For the Native engine, which works on the drops in the picture only while there are any.)
#[allow(dead_code)]
pub fn drops_fall() -> Option<bool> {
    match (FALLS.load(Ordering::Relaxed), LEVEL.load(Ordering::Acquire)) {
        (0, 0) => None,
        // SAFETY: [`look_at`]'s: an aligned word of the image's data, which stays mapped as long as the process.
        (0, level) => Some(f32::from_bits(unsafe { AtomicU32::from_ptr(level as *mut u32) }.load(Ordering::Relaxed)) > RAINS),
        (falls, _) => Some(falls == 2),
    }
}

/// One frame of the title's weather, right after its own update; `asked` is how hard [`rain`] asked it to rain.
///
/// # Safety
/// On the title's weather thread.
pub unsafe fn after_update(asked: Option<f32>) {
    let Some(title) = TITLE.get() else { return };
    // SAFETY: the table's places are this image's.
    let taken = unsafe { rain::taken(title.base, &title.state) };
    // SAFETY: as above, an aligned pointer of its data.
    let camera = unsafe { ((title.base + title.rain.camera) as *const usize).read_volatile() };
    let level = title.float(title.rain.level);
    let falls = asked.or((level.is_finite() && level > RAINS).then_some(level.min(1.0)));
    falls_now(falls);
    let overhead = if falls.is_some() { rain_overhead(title.clouds()) } else { 0 };
    let sky = match falls {
        _ if camera != 0 && rain::read_word(camera) == Some(title.rain.camera_dry) => Sky::Hidden,
        Some(_) if overhead > 0 => Sky::Theirs,
        Some(rain) => Sky::Rains(rain),
        None => Sky::Dry,
    };
    let scripts = title.ground.asked.map(|at| Some(title.float(at)).filter(|a| *a >= 0.0));
    let mut now = NOW.lock().unwrap_or_else(|e| e.into_inner());
    let Now { ground, before, said } = &mut *now;
    let time = Instant::now();
    let dt = before.replace(time).map_or(0.0, |before| (time - before).as_secs_f32());
    ground.amounts = ground.amounts.step(sky, scripts, dt);
    ground.free = taken.is_none();

    let Some(what) = What::now(sky, taken, ground.amounts.is_dry()) else { return };
    if what == said.what && said.at.is_none_or(|(at, after)| at.elapsed() < after) {
        return;
    }
    let after = if what == said.what { AGAIN } else { SETTLED };
    *said = Said { what, at: (what != What::Dry).then_some((time, after)) };
    let Amounts { wet, puddles } = ground.amounts;
    let found = || title.found(ground, overhead);
    let script = if scripts.iter().any(Option::is_some) { ", a script asks for an amount of its own" } else { "" };
    match what {
        What::Dry => tracing::info!("ground: as the title has it (LEONIDA_WET_GROUND)"),
        What::Theirs => tracing::info!("ground: its clouds rain and the title wets it{script}; it has: {} (LEONIDA_WET_GROUND)", found()),
        What::GetsWet => tracing::info!(
            "ground: wet {wet:.2}, puddles {puddles:.2}, lent under drops no cloud here lets fall{script}; by itself the \
             title has: {} (LEONIDA_WET_GROUND)",
            found(),
        ),
        What::Dries => tracing::info!(
            "ground: wet {wet:.2}, puddles {puddles:.2}, it dries; by itself the title has: {} (LEONIDA_WET_GROUND)",
            found(),
        ),
        What::Left(who) => tracing::info!("ground: wet {wet:.2}, puddles {puddles:.2}, not lent: {who} (LEONIDA_WET_GROUND)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [Option<f32>; 2] = [None; 2];
    /// A frame, in seconds.
    const FRAME: f32 = 1.0 / 30.0;
    const DRY: [f32; 4] = [0.0, 1.0, 0.0, 1.0];

    /// The title's limits, and the time cycle's own, written anew before each frame is handed over.
    struct World {
        limits: [AtomicU32; 4],
        cycle: [f32; 4],
        ground: Ground,
    }

    impl World {
        fn new(cycle: [f32; 4]) -> Self {
            Self { limits: cycle.map(|v| AtomicU32::new(v.to_bits())), cycle, ground: Ground::new() }
        }

        /// One frame: the limits it is drawn with.
        fn frame(&mut self, sky: Sky, free: bool, asked: [Option<f32>; 2]) -> [f32; 4] {
            self.ground.amounts = self.ground.amounts.step(sky, asked, FRAME);
            self.ground.free = free;
            for (limit, own) in self.limits.iter().zip(self.cycle) {
                limit.store(own.to_bits(), Ordering::Relaxed);
            }
            self.hand_over()
        }

        fn hand_over(&mut self) -> [f32; 4] {
            self.ground.lend(self.limits.each_ref());
            self.limits.each_ref().map(|v| f32::from_bits(v.load(Ordering::Relaxed)))
        }

        fn run(&mut self, seconds: f32, sky: Sky) -> [f32; 4] {
            for _ in 0..(seconds / FRAME) as usize {
                self.frame(sky, true, NONE);
            }
            self.frame(sky, true, NONE)
        }
    }

    #[test]
    fn whether_drops_fall_is_the_titles_to_say_until_this_knows() {
        assert_eq!(drops_fall(), None);
        // (An image of one word: how hard it rains, at its very beginning.)
        let level: &'static AtomicU32 = Box::leak(Box::new(AtomicU32::new(0)));
        let mut table = leonida_game::hooks::hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93").and_then(|h| h.weather).unwrap();
        table.rain.level = 0;
        // SAFETY: that word, which stays.
        unsafe { look_at(&table, level as *const AtomicU32 as usize) };
        for (now, falls) in [(0.0, false), (0.3, true), (f32::NAN, false), (0.005, false)] {
            level.store(f32::to_bits(now), Ordering::Relaxed);
            assert_eq!(drops_fall(), Some(falls), "{now}");
        }
        level.store(f32::to_bits(1.0), Ordering::Relaxed);
        falls_now(Some(0.4));
        assert_eq!(drops_fall(), Some(true));
        falls_now(None);
        assert_eq!(drops_fall(), Some(false));
    }

    #[test]
    fn the_ground_gets_wet_bit_by_bit_and_the_puddles_after_it() {
        let mut world = World::new(DRY);
        let first = world.frame(Sky::Rains(0.6), true, NONE);
        assert!(first[0] > 0.0 && first[0] < 0.01, "{first:?}");
        let soon = world.run(4.0, Sky::Rains(0.6));
        assert!((0.4..0.6).contains(&soon[0]), "{soon:?}");
        assert!(soon[2] > 0.0 && soon[2] < 0.3 * soon[0], "{soon:?}");
        assert_eq!([soon[1], soon[3]], [1.0, 1.0], "the most is the title's");
        assert_eq!(world.run(60.0, Sky::Rains(0.6)), [1.0; 4]);
    }

    #[test]
    fn a_shower_takes_longer_than_a_storm_and_ends_as_wet() {
        let after = |rain, seconds| World::new(DRY).run(seconds, Sky::Rains(rain));
        let (shower, storm) = (after(0.2, 4.0), after(1.0, 4.0));
        assert!(shower[0] < 0.25 * storm[0] && shower[2] < 0.25 * storm[2], "{shower:?} {storm:?}");
        assert_eq!(after(0.2, 200.0), [1.0; 4]);
    }

    #[test]
    fn it_dries_bit_by_bit_and_all_is_the_titles_again() {
        // Once the rain is over, and as well where the clouds begin to rain by themselves.
        for sky in [Sky::Dry, Sky::Theirs] {
            let mut world = World::new(DRY);
            world.run(60.0, Sky::Rains(1.0));
            let after = world.run(30.0, sky);
            assert!((0.65..0.75).contains(&after[0]), "{after:?}");
            assert_eq!(world.run(100.0, sky), DRY);
            assert!(world.ground.amounts.is_dry());
            assert!(world.ground.limits.iter().all(|l| l.ours.is_none()));
        }
    }

    #[test]
    fn a_mission_gets_the_titles_own_at_once() {
        let own = [0.1, 0.4, 0.0, 0.2];
        let mut world = World::new(own);
        assert_eq!(world.run(60.0, Sky::Rains(1.0)), [1.0; 4], "a most under the least goes with it");
        assert_eq!(world.frame(Sky::Rains(1.0), false, NONE), own);
        // Also where the time cycle was not worked out anew.
        world.frame(Sky::Rains(1.0), true, NONE);
        world.ground.free = false;
        assert_eq!(world.hand_over(), own);
        assert_eq!(world.frame(Sky::Rains(1.0), true, NONE)[0], 1.0, "as wet after it as the rain left it");
    }

    #[test]
    fn the_titles_own_stays_where_it_is_wetter() {
        let own = [1.0, 1.0, 1.0, 1.0];
        assert_eq!(World::new(own).run(60.0, Sky::Rains(0.6)), own);
        let mut world = World::new(DRY);
        world.run(60.0, Sky::Rains(1.0));
        // Its night's fog comes: its own from then on (what is there may be taken for ours for one frame).
        world.cycle = own;
        world.frame(Sky::Dry, true, NONE);
        assert_eq!(world.frame(Sky::Dry, true, NONE), own);
        assert!(world.ground.limits.iter().all(|l| l.ours.is_none()));
    }

    #[test]
    fn an_amount_that_is_asked_for_is_not_gone_past() {
        let mut world = World::new(DRY);
        for _ in 0..30 * 60 {
            world.frame(Sky::Rains(0.6), true, [Some(0.51), None]);
        }
        let limits = world.frame(Sky::Rains(0.6), true, [Some(0.51), None]);
        assert_eq!([limits[0], limits[2]], [0.51; 2], "puddles stay on ground that is wet");
    }

    #[test]
    fn under_water_nothing_moves_and_a_long_stop_counts_for_one_step() {
        let wet = Amounts { wet: 0.5, puddles: 0.3 };
        assert_eq!(wet.step(Sky::Hidden, NONE, FRAME), wet);
        assert_eq!(wet.step(Sky::Dry, NONE, 3600.0), wet.step(Sky::Dry, NONE, LONGEST));
        assert_eq!(wet.step(Sky::Dry, NONE, f32::NAN), wet);
    }

    #[test]
    fn a_limit_that_is_no_number_is_left() {
        let limits = World::new([f32::NAN, 0.0, 0.0, 0.0]).run(10.0, Sky::Rains(1.0));
        assert!(limits[0].is_nan() && limits[1] == 1.0);
    }

    #[test]
    fn only_the_cells_over_the_camera_count() {
        let grids: Vec<_> = (0..2 * RainPlaces::CELLS).map(|_| [const { AtomicU32::new(0) }; 2]).collect();
        let rains = |x: usize, y: usize, z: usize| {
            grids[(z * 16 + y) * 16 + x][0].store(1 << (8 * RainPlaces::CELL_RAIN), Ordering::Relaxed);
            rain_overhead(&grids)
        };
        grids[7 * 16 + 7][0].store(0xFF00_FFFF, Ordering::Relaxed);
        assert_eq!(rains(0, 7, 0), 0, "to the side; and what is not rain does not count");
        assert_eq!(rains(8, 7, 0), 1);
        assert_eq!(rains(6, 9, 3), 2);
        assert_eq!(rains(9, 9, 4), 3, "the other of the two");
        let all = grids.iter().for_each(|c| c[0].store(u32::MAX, Ordering::Relaxed));
        assert_eq!((all, rain_overhead(&grids)), ((), 2 * RainPlaces::CELLS / 16));
    }

    #[test]
    fn the_log_says_who_wets_the_ground() {
        let now = |sky, taken, dry| What::now(sky, taken, dry);
        assert_eq!(now(Sky::Hidden, None, false), None);
        assert_eq!(now(Sky::Rains(0.6), None, true), Some(What::GetsWet));
        assert_eq!(now(Sky::Theirs, None, true), Some(What::Theirs));
        assert_eq!([now(Sky::Dry, None, false), now(Sky::Dry, None, true)], [Some(What::Dries), Some(What::Dry)]);
        let mission = Some("a mission");
        assert_eq!([now(Sky::Rains(0.6), mission, false), now(Sky::Theirs, mission, true)], [Some(What::Left("a mission")), Some(What::Dry)]);
    }
}
