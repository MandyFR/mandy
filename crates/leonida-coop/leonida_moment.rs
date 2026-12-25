// The moment a place of this PC's player belongs to: included into `coop.rs` so it can read its session. Written for Leonida.
//
// A place was said with the time of the update that said it. But the title moves everybody on by the length of a picture it
// has measured before, and what an update reads may be what the picture before made: the place was up to a picture older
// than said, now more, now less, as no two pictures take the same time. The others carry the player on from that place and
// that time, and at 100 km/h three milliseconds are eight centimetres, to and fro at every packet: a car that shivers, the
// more so the faster it goes, on the best of lines.
//
// Which of the title's moments a place belongs to is not taken for granted: the player's own way says it. What they went
// between two updates, by their speed, is a time, and that of the clocks that shows the same time is the one; where they
// all show the same, that of the picture before, for so it is in the title ([`Which`]). The cars of
// the host's streets are read at the same update, and are of the same moment: their places are said with it too, and while
// the host stands about on foot it is their way that tells.

/// `LEONIDA_ONLINE_MOMENT=0`: the time of the update, as before.
fn says_its_moment() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::hook::leonida_stays_on(&ON, "LEONIDA_ONLINE_MOMENT")
}

/// The title's own clock at this update, in ms (0: not known).
static TITLE_CLOCK_MS: AtomicU32 = AtomicU32::new(0);

/// `hook.rs`, before each update of the session.
pub(crate) fn leonida_title_clock_is(ms: u32) {
    TITLE_CLOCK_MS.store(ms, Ordering::Relaxed);
}

/// What a place's time may be.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Moment {
    /// That of the update.
    Update,
    /// The title's clock, now and at the update before.
    Title,
    TitleBefore,
    /// That of the update before.
    UpdateBefore,
}

const MOMENTS: [Moment; 4] = [Moment::Update, Moment::Title, Moment::TitleBefore, Moment::UpdateBefore];
/// The title's clock is never believed to be farther than this from this PC's, in ms.
const TITLE_STRAYS_MS: f32 = 25.0;
/// Farther than this from where it was in the mean, it goes slower than this PC's, or stood still for a while: this PC's own
/// is taken meanwhile.
const TITLE_PACE_MS: f32 = 10.0;
/// An update that took longer than this was a halt, for a game whose updates take `takes_ms` as a rule (the rule of
/// `is_a_halt`): nothing is learnt from it, and it is said as it is. With 90 ms for every game, one of 12 pictures a second
/// had a halt at every other one, and its car went back and forth by a picture.
fn halt_from_ms(takes_ms: f32) -> u32 {
    (1.8 * takes_ms + 12.0).max(90.0) as u32
}
/// Slower than this, in m/s, a way says nothing of a time.
const TELLS_MPS: f32 = 4.0;

/// The four times of an update, in [`MOMENTS`]'s order.
#[derive(Clone, Copy, Debug)]
struct Times {
    at: [u32; 4],
    /// The title's clock can be read, and goes as this PC's does.
    title: bool,
    /// The update before is known: without it two of the four are not.
    whole: bool,
}

/// Whether the places are of the picture before, or of this one.
///
/// Pictures that all take the same time say nothing of it, for then all four clocks do: what tells is a picture that took
/// longer, or less, than the one before it, and only that is looked at. At a steady 60 a second the four were compared all
/// the same, by what is left of them in whole milliseconds: the wrong one could be taken, and kept, and at 100 km/h that is
/// half a metre.
#[derive(Clone, Copy, Debug)]
struct Which {
    /// For the picture before above 0, for this one below; as far as [`SURE`] either way, so that a clock that was taken
    /// wrongly is left again after as much as there can be.
    score: f32,
    /// `None`: nothing speaks for either yet, and it is taken for this one.
    before: Option<bool>,
    told: bool,
}

/// The moment is settled from this on, and no more than that is remembered of what was seen.
const SETTLES: f32 = 15.0;
const SURE: f32 = 30.0;
/// The two pictures differ enough by this much, in ms: by the title's clock, and by this PC's, which is looked at now
/// sooner, now later in an update.
const UNEVEN_MS: i32 = 3;
const UNEVEN_PC_MS: i32 = 5;
/// A way that fits neither of the two by this says nothing of them: its speed was not what it was said to be.
const FITS_MS: f32 = 4.0;

impl Which {
    const NOTHING_SEEN: Self = Self { score: 0.0, before: None, told: false };

    /// The title's clock can be read: then its places are taken for those of the picture before until something speaks
    /// against it. So they were in each of five sessions of the game (23 December 2026), by the cars of its streets: off by
    /// 1 to 2 ms in four of them, where the time of the update was off by 7 to 10.
    fn starts_as_the_title_does(&mut self) {
        if self.before.is_none() {
            (self.score, self.before) = (SETTLES, Some(true));
            tracing::info!("online: the places of this PC are taken for those of the picture before, as the title's were so far");
        }
    }

    /// Which of [`MOMENTS`] that is, by the title's clock or without it.
    const fn is(&self, title: bool) -> usize {
        match (self.before, title) {
            (Some(true), true) => 2,
            (Some(true), false) => 3,
            (_, true) => 1,
            (_, false) => 0,
        }
    }

    /// Somebody went for `went_ms`, `by` their way, from a look at `were` to one at `are`.
    fn learn(&mut self, went_ms: f32, were: &Times, are: &Times, by: &str) {
        if !were.whole || !are.whole {
            return;
        }
        let title = were.title && are.title;
        let (this, before, uneven_ms) = if title { (1, 2, UNEVEN_MS) } else { (0, 3, UNEVEN_PC_MS) };
        let took = |i: usize| are.at[i].wrapping_sub(were.at[i]) as i32;
        let off = |i: usize| (took(i) as f32 - went_ms).abs().min(30.0);
        if (took(this) - took(before)).abs() < uneven_ms || off(this).min(off(before)) > FITS_MS {
            return;
        }
        self.score = (self.score + (off(this) - off(before)).clamp(-10.0, 10.0)).clamp(-SURE, SURE);
        let was = self.before;
        if self.score.abs() >= SETTLES {
            self.before = Some(self.score > 0.0);
        }
        let sure = self.score.abs() >= SURE && !self.told;
        if sure || self.before != was {
            self.told |= sure;
            tracing::info!(
                "online: the places of this PC are those of {:?}, by {by} ({went_ms:.1} ms, where this picture took {} and the one before {})",
                MOMENTS[self.is(title)], took(this), took(before)
            );
        }
    }
}

/// A car of the host's streets, as it was said last: its number, the times then, where it was and how fast.
type StreetCar = (u32, Times, [f32; 3], [f32; 3]);
/// So many are looked at.
const STREET_CARS: usize = 4;
/// The player's own way says it better than theirs, for this long after it did.
const OWN_WAY_MS: i32 = 2_000;

/// How this PC's places get their time.
#[derive(Clone, Debug)]
struct OwnMoments {
    /// The update before: its time, the title's clock, and where the player was, how fast.
    last: Option<(u32, u32, [f32; 3], [f32; 3])>,
    /// The times of this update; of the one before while it is looked at.
    were: Times,
    /// This PC's clock less the title's, brought there little by little.
    ahead_ms: Option<f32>,
    which: Which,
    /// When the player's own way said something last.
    own_ms: Option<u32>,
    cars: Vec<StreetCar>,
    said: Option<u32>,
}

impl OwnMoments {
    const fn new() -> Self {
        let were = Times { at: [0; 4], title: false, whole: false };
        Self { last: None, were, ahead_ms: None, which: Which::NOTHING_SEEN, own_ms: None, cars: Vec::new(), said: None }
    }

    /// The time of what is read at the update of `now`, with the title's clock at `title` (0: not known), of a player at
    /// `pos` who goes at `vel`, in a game whose updates take `takes_ms` as a rule.
    fn of(&mut self, now: u32, title: u32, pos: [f32; 3], vel: [f32; 3], takes_ms: f32) -> u32 {
        let halt_ms = halt_from_ms(takes_ms);
        let since = |a: u32, b: u32| a.wrapping_sub(b) as i32;
        let before = self.last.replace((now, title, pos, vel));
        let known = title != 0 && before.is_some_and(|b| b.1 != 0 && (0..=200).contains(&since(title, b.1)));
        let is_ahead = since(now, title) as f32;
        let gap = before.map_or(u32::MAX, |b| now.wrapping_sub(b.0));
        let ahead = match self.ahead_ms {
            Some(was) if known && gap < halt_ms => {
                (was + (is_ahead - was) * 0.05).clamp(is_ahead - TITLE_STRAYS_MS, is_ahead + TITLE_STRAYS_MS)
            }
            _ => is_ahead,
        };
        self.ahead_ms = (title != 0).then_some(ahead);
        let by_title = |ms: u32| if known { ms.wrapping_add_signed(ahead.round() as i32) } else { now };
        let (was_now, was_title) = before.map_or((now, title), |b| (b.0, b.1));
        let are = Times {
            at: [now, by_title(title), by_title(was_title), was_now],
            title: known && (ahead - is_ahead).abs() < TITLE_PACE_MS,
            whole: before.is_some(),
        };
        let were = std::mem::replace(&mut self.were, are);
        if are.title {
            self.which.starts_as_the_title_does();
        }
        if gap >= halt_ms {
            return self.say(now);
        }
        if let Some((_, _, from, was)) = before
            && let Some(went_ms) = way_in_ms(from, was, pos, vel)
        {
            self.which.learn(went_ms, &were, &are, "its player's way");
            self.own_ms = Some(now);
        }
        self.say(are.at[self.which.is(are.title)])
    }

    /// The time of the places of the streets' cars that are read at this update, `now`; `None` when there was no update of
    /// the player's just before. `cars`: the number, the place and the speed of each.
    fn of_the_streets(&mut self, now: u32, cars: impl Iterator<Item = (u32, [f32; 3], [f32; 3])>) -> Option<u32> {
        let age = |at: u32| now.wrapping_sub(at) as i32;
        self.last.filter(|l| (0..50).contains(&age(l.0)))?;
        // (Words of people alone, as go out between two of the streets, say nothing and are no reason to forget the cars.)
        let mut cars = cars.filter(|c| dist3(c.2, [0.0; 3]) >= TELLS_MPS).take(STREET_CARS).peekable();
        if cars.peek().is_some() && !self.own_ms.is_some_and(|at| (0..OWN_WAY_MS).contains(&age(at))) {
            let were = std::mem::take(&mut self.cars);
            for (id, pos, vel) in cars {
                let was = were.iter().find(|w| w.0 == id);
                if let Some((_, times, from, was)) = was
                    && let Some(went_ms) = way_in_ms(*from, *was, pos, vel)
                {
                    self.which.learn(went_ms, times, &self.were, "that of the streets' cars");
                }
                self.cars.push((id, self.were, pos, vel));
            }
        }
        self.said.filter(|said| (-20..250).contains(&age(*said)))
    }

    /// Never before what was said already, or the others take it for an old one.
    fn say(&mut self, at: u32) -> u32 {
        let at = match self.said {
            Some(said) if (at.wrapping_sub(said) as i32) <= 0 && (said.wrapping_sub(at)) < 250 => said.wrapping_add(1),
            _ => at,
        };
        self.said = Some(at);
        at
    }
}

/// How long who went from `from` at `was` to `pos` at `vel` took, in ms; `None` if their way does not say it.
fn way_in_ms(from: [f32; 3], was: [f32; 3], pos: [f32; 3], vel: [f32; 3]) -> Option<f32> {
    let mean: [f32; 3] = std::array::from_fn(|i| (was[i] + vel[i]) * 0.5);
    let speed = dist3(mean, [0.0; 3]);
    if speed < TELLS_MPS || dist3(was, vel) > 0.1 * speed {
        return None;
    }
    let way: f32 = (0..3).map(|i| (pos[i] - from[i]) * mean[i] / speed).sum();
    let ms = way / speed * 1000.0;
    (0.5..250.0).contains(&ms).then_some(ms)
}

/// The time this update's place is said with.
fn moment_of_own_place(rt: &mut CoopRuntime, now_ms: u64, local: &LocalCoopFrame) -> u32 {
    let pos = if local.in_vehicle { local.veh_pos } else { local.pos };
    let title = TITLE_CLOCK_MS.load(Ordering::Relaxed);
    if !says_its_moment() {
        return now_ms as u32;
    }
    let takes_ms = UPDATE_TAKES.load(Ordering::Relaxed) as f32 / 16.0;
    rt.moments.of(now_ms as u32, title, pos, local.vel, takes_ms)
}

/// The time of the places of the host's street that this very update read, for the thread that tells of them a little later:
/// asked by then, it was that of the next update, or none; two pictures had one time, and a guest throws the second away.
pub(crate) fn leonida_moment_of_streets(cars: impl Iterator<Item = (u32, [f32; 3], [f32; 3])>) -> u32 {
    let now_ms = leonida_now_ms();
    if !says_its_moment() {
        return now_ms;
    }
    COOP_RUNTIME.try_lock().ok().and_then(|mut rt| rt.moments.of_the_streets(now_ms, cars)).unwrap_or(now_ms)
}

/// The time the places of the host's cars and people are said with, which this update read.
fn moment_of_the_streets(rt: &mut CoopRuntime, now_ms: u32, vehs: &[WorldSyncEntity]) -> u32 {
    if !says_its_moment() {
        return now_ms;
    }
    let cars = vehs.iter().map(|v| (v.net_id, v.pos, v.vel));
    rt.moments.of_the_streets(now_ms, cars).unwrap_or(now_ms)
}

#[cfg(test)]
mod leonida_moment_tests {
    use super::*;

    /// From 0 to 1.
    fn part(dice: &mut u64) -> f64 {
        (crate::coop::splitmix64_next(dice) >> 40) as f64 / f64::from(1u32 << 24)
    }

    impl OwnMoments {
        fn is(&self) -> Moment {
            MOMENTS[self.which.is(self.were.title)]
        }
    }

    /// A car at 28 m/s; a picture takes `least` ms to half as much again, and the update comes up to 3 ms after it began.
    /// What each update reads is the place of `reads` pictures before. `title`: the clock is known. Gives how far the times
    /// said are from those of the places, in ms: in the mean, and at most from that; and which it is taken for.
    fn drive_at(least: f32, reads: usize, title: bool, slow: f32) -> (f32, f32, Moment) {
        let mut own = OwnMoments::new();
        let (mut now, mut clock, mut dice) = (10_000.0f32, 77_000.0f32, 9u64);
        let mut part = || (crate::coop::splitmix64_next(&mut dice) >> 40) as f32 / (1u64 << 24) as f32;
        let (mut pictures, mut off, mut was) = (vec![], vec![], 0u32);
        for i in 0..900 {
            let took = least * (1.0 + 0.6 * part());
            (now, clock) = (now + took, clock + took * slow);
            pictures.push((now, clock));
            let update = (now + 3.0 * part()) as u32;
            let (at, title_at) = pictures[i - reads.min(i)];
            let place = [title_at * 0.028, 0.0, 0.0];
            let said = own.of(update, if title { clock as u32 } else { 0 }, place, [28.0, 0.0, 0.0], least * 1.3);
            assert!(said > was, "{said} after {was}");
            was = said;
            if i > 300 {
                off.push(said as f32 - at);
            }
        }
        let mean = off.iter().sum::<f32>() / off.len() as f32;
        let most = off.iter().map(|o| (o - mean).abs()).fold(0.0, f32::max);
        (mean, most, own.is())
    }

    fn drive(reads: usize, title: bool, slow: f32) -> (f32, f32, Moment) {
        drive_at(13.0, reads, title, slow)
    }

    #[test]
    fn a_slow_game_has_no_halt_at_every_picture() {
        // From 22 pictures a second to 6: 70 ms and more each, some over 90.
        for least in [35.0, 50.0, 60.0, 70.0, 80.0, 100.0] {
            for title in [true, false] {
                let (mean, most, is) = drive_at(least, 1, title, 1.0);
                assert_eq!(is, if title { Moment::TitleBefore } else { Moment::UpdateBefore }, "{least} ms");
                assert!(mean.abs() < 4.0 && most < 6.0, "{least} ms: {mean} ms off, and up to {most} to and fro");
            }
        }
        // A quick one has one from 90 ms on, as before.
        assert_eq!([16.7, 40.0, 43.0, 80.0].map(halt_from_ms), [90, 90, 90, 156]);
    }

    #[test]
    fn a_place_is_said_with_the_time_it_was_made_for() {
        // As the title has it: the picture before.
        let (mean, most, is) = drive(1, true, 1.0);
        assert_eq!(is, Moment::TitleBefore);
        assert!(mean.abs() < 3.0 && most < 2.5, "{mean} ms off, and up to {most} to and fro");
        // Or that of now.
        let (mean, most, _) = drive(0, true, 1.0);
        assert!(mean.abs() < 3.0 && most < 3.5, "{mean} ms off, and up to {most} to and fro");
    }

    #[test]
    fn without_the_titles_clock_this_pcs_does() {
        let (mean, most, is) = drive(1, false, 1.0);
        assert_eq!(is, Moment::UpdateBefore);
        assert!(mean.abs() < 3.0 && most < 3.5, "{mean} ms off, and up to {most} to and fro");
        assert_eq!(drive(0, false, 1.0).2, Moment::Update);
    }

    #[test]
    fn a_title_in_slow_motion_does_not_take_the_time_with_it() {
        for reads in [0, 1] {
            let (mean, most, _) = drive(reads, true, 0.3);
            assert!(mean.abs() < 60.0 && most < 40.0, "{mean} ms off, and up to {most} to and fro");
        }
    }

    #[test]
    fn a_halt_is_not_said_as_the_time_before_it() {
        let mut own = OwnMoments::new();
        let mut t = 5_000;
        for _ in 0..200 {
            t += 17;
            own.of(t, t + 9, [t as f32 * 0.02, 0.0, 0.0], [20.0, 0.0, 0.0], 17.0);
        }
        // The title makes up for 50 ms of 400.
        assert_eq!(own.of(t + 400, t + 59, [t as f32 * 0.02, 0.0, 0.0], [20.0, 0.0, 0.0], 17.0), t + 400);
        // Nor before what was said of them meanwhile.
        own.said = Some(t + 420);
        assert_eq!(own.of(t + 417, t + 76, [0.0; 3], [20.0, 0.0, 0.0], 17.0), t + 421);
    }

    #[test]
    fn it_is_known_before_a_slow_game_has_driven_for_a_second() {
        // Of 13 pictures a second: 77 ms each, more or less, and what is read is of the one before.
        let (mut own, mut now, mut before, mut off) = (OwnMoments::new(), 9_000u32, 9_000u32, vec![]);
        for i in 0..40u32 {
            now += [70, 84, 76, 65, 88][(i % 5) as usize];
            let said = own.of(now, 0, [before as f32 * 0.02, 0.0, 0.0], [20.0, 0.0, 0.0], 77.0);
            off.push((now, said as i32 - before as i32));
            before = now;
        }
        let late: Vec<_> = off.iter().filter(|o| o.0 > 9_000 + 1_000).collect();
        assert!(late.iter().all(|o| o.1.abs() < 3), "{late:?}");
    }

    #[test]
    fn a_host_on_foot_learns_it_from_the_cars_around() {
        let mut own = OwnMoments::new();
        let (mut now, mut dice, mut pictures, mut said_ms) = (10_000.0f32, 9u64, vec![], 0u32);
        let mut part = || (crate::coop::splitmix64_next(&mut dice) >> 40) as f32 / (1u64 << 24) as f32;
        let mut most = 0.0f32;
        for i in 0..1_200usize {
            now += 13.0 + 8.0 * part();
            pictures.push(now);
            let update = (now + 3.0 * part()) as u32;
            // The title's clock is not known: harder still.
            own.of(update, 0, [0.0; 3], [0.0; 3], 17.0);
            if update - said_ms < 70 {
                continue;
            }
            said_ms = update;
            let at = pictures[i - 1.min(i)];
            let car = |id: u32, v: f32| (id, [at * v / 1000.0, id as f32 * 9.0, 0.0], [v, 0.0, 0.0]);
            let said = own.of_the_streets(update, [car(1, 9.0), car(2, 14.0), car(3, 0.0)].into_iter()).unwrap();
            if i > 600 {
                most = most.max((said as f32 - at).abs());
            }
        }
        assert_eq!((own.is(), own.own_ms), (Moment::UpdateBefore, None));
        assert!(most < 5.0, "{most} ms off");
        // Without an update of the player's there is no moment of one.
        assert_eq!(own.of_the_streets(now as u32 + 5_000, std::iter::empty()), None);
    }

    /// A car at 100 km/h in a game held at 60 pictures a second, each half a millisecond longer or shorter than that, and
    /// one of `uneven` ten more; the title's clock can be read. At picture `i` the place is that of `reads(i)` before. How
    /// far the times said are from those of the places, in ms.
    fn at_a_steady_sixty(seed: u64, pictures: usize, uneven: f64, reads: impl Fn(usize) -> usize) -> Vec<f64> {
        let (mut own, mut dice) = (OwnMoments::new(), seed.wrapping_mul(0x9E37_79B9) + 1);
        let (mut now, mut all, mut off) = (10_000.0f64, vec![], vec![]);
        for i in 0..pictures {
            now += 1_000.0 / 60.0 + part(&mut dice) - 0.5 + if part(&mut dice) < 1.0 / uneven { 10.0 } else { 0.0 };
            all.push(now);
            let (update, title) = ((now + 3.0 * part(&mut dice)) as u32, (now + 67_000.0) as u32);
            let at = all[i - reads(i).min(i)];
            let said = own.of(update, title, [(at * 0.0278) as f32, 0.0, 0.0], [27.8, 0.0, 0.0], 16.7);
            off.push(f64::from(said) - at);
        }
        off
    }

    #[test]
    fn at_a_steady_sixty_it_is_the_right_one_from_the_first_picture() {
        // All four clocks say the same there but for what is left in whole milliseconds, and that was gone by.
        for seed in 0..60 {
            let off = at_a_steady_sixty(seed, 1_200, f64::INFINITY, |_| 1);
            let most = off[3..].iter().fold(0.0f64, |m, o| m.max(o.abs()));
            assert!(most < 6.0, "draw {seed}: {most:.1} ms off");
        }
    }

    #[test]
    fn a_moment_that_was_taken_wrongly_is_left_again() {
        for seed in 0..60 {
            // The places are those of the same picture here, and not of the one before as the title's were so far.
            let off = at_a_steady_sixty(seed, 1_200, 50.0, |_| 0);
            assert!(off[5].abs() > 10.0, "or this test says nothing: {:.1} ms", off[5]);
            let late = off[900..].iter().fold(0.0f64, |m, o| m.max(o.abs()));
            assert!(late < 6.0, "draw {seed}: {late:.1} ms off after a quarter of a minute");
            // And if that changed after twenty seconds of it.
            let off = at_a_steady_sixty(seed, 2_400, 50.0, |i| usize::from(i < 1_200));
            let late = off[2_100..].iter().fold(0.0f64, |m, o| m.max(o.abs()));
            assert!(late < 6.0, "draw {seed}: {late:.1} ms off a quarter of a minute after it changed");
        }
    }

    #[test]
    fn pictures_that_are_all_alike_say_nothing_of_it() {
        let mut which = Which::NOTHING_SEEN;
        let times = |at: [u32; 4]| Times { at, title: true, whole: true };
        let (were, even, longer) = (times([0; 4]), times([17, 17, 16, 17]), times([28, 27, 17, 17]));
        for _ in 0..500 {
            which.learn(16.0, &were, &even, "nobody's way");
            // Nor does a way that fits none of them.
            which.learn(50.0, &were, &longer, "nobody's way");
        }
        assert_eq!((which.score, which.before), (0.0, None));
        // Two that took longer do, whichever of the two it is.
        (0..2).for_each(|_| which.learn(17.0, &were, &longer, "a car's way"));
        assert_eq!(which.before, Some(true));
        (0..5).for_each(|_| which.learn(27.0, &were, &longer, "a car's way"));
        assert_eq!(which.before, Some(false));
    }

    #[test]
    fn who_stands_or_turns_says_nothing_of_the_time() {
        let north = |v: f32| [0.0, v, 0.0];
        assert!((way_in_ms(north(0.0), north(20.0), north(0.4), north(20.0)).unwrap() - 20.0).abs() < 0.01);
        assert_eq!(way_in_ms(north(0.0), north(2.0), north(0.04), north(2.0)), None);
        assert_eq!(way_in_ms(north(0.0), north(20.0), north(0.4), [8.0, 18.0, 0.0]), None);
        assert_eq!(way_in_ms(north(0.0), north(20.0), north(9.0), north(20.0)), None, "put elsewhere");
    }
}
