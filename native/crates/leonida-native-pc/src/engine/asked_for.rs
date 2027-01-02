//! How long a frame may ask for the levels of textures: by itself as long as it takes, as the title has it, and no longer than is said with
//! `LEONIDA_NATIVE_ASKED_FOR=<ms a frame>[,<jobs>]` (1: a millisecond; 0: as by itself).
//!
//! The title gathers the textures that change their levels in jobs. `tex_mip_jobs_finish_q` 0x144FD22D0 takes those that wait, the oldest first, and
//! `tex_mip_residency_update_q` ([`super::textures`]) gives the old levels up, makes the textures and asks for the reads. After a turn several wait, and one
//! frame pays for all. In six drives on an RTX 5090 the end of the draws took 4 ms and more in 28 to 37 long frames, and in 4 to 6 with a millisecond a frame.
//! That a game has more frames or fewer hitches with it was not shown, so it is only for who asks. Who does not: the jobs are counted and timed for the log, and
//! none is touched.
//!
//! Every job has the number of the frame it may begin in, and the title stops at the first whose frame is not there yet. So when a frame has had its time, the
//! next job gets the next frame's number, and the title stops by its own rule. The order stays. The time is looked at behind a job, so that one goes in every
//! frame at the least. Who wants all of them now does not look at the number.
//!
//! The longer the line, the more time a frame has ([`has`]), and with so many jobs in it nobody waits ([`MANY`], unless it is said).
//!
//! While the card's memory is short ([`crate::render::card_memory_short`]) nobody waits, so on a card that is nearly always
//! full this does nothing. Without that rule, with 7,000 MB on an RTX 5090, two drives had 1.4 % fewer frames a second with the wait, and more hitches. Why is
//! not known; what a job gives back comes later by as many frames as it waits.
//!
//! While the title loads behind a black picture, and in a few other places, it lets a job have any number of textures; nobody waits then either.
//!
//! (Origin: `native/NOTICE.md`.)

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

mod place {
    /// The title's number of this frame.
    pub const FRAME: usize = 0xA94_37AC;
    /// How many textures a job of the title's may have: [`super::USUAL`], and 1,048,576 while it loads behind a black picture and in a few other places.
    pub const LARGEST: usize = 0x9C3_E1C4;
    /// A job's next one, and the frame it may begin in.
    pub const NEXT: usize = 0;
    pub const FROM: usize = 0x88;
    /// Unless all are wanted: does the first job's frame come later? Then none begins.
    pub const ASKS: (usize, [u8; 25]) = (
        0x4FD_231A,
        [0x80, 0x7C, 0x24, 0x2F, 0, 0x75, 0x12, 0x8B, 0x0D, 0x85, 0x14, 0x97, 0x05, 0x3B, 0x88, 0x88, 0, 0, 0, 0x0F, 0x82, 0xD7, 0, 0, 0],
    );
    /// A job that was read gets a number again before anybody looks at it for its old levels.
    pub const AGAIN: (usize, [u8; 6]) = (0x12_2151, [0x89, 0x81, 0x88, 0, 0, 0]);
}

/// So many jobs in line wait no longer: the title has 64, and changes no texture's levels without a free one. (In six drives on an RTX 5090 17 were the most.)
const MANY: usize = 32;

/// So many textures a job may have while the game is played.
const USUAL: u32 = 512;

/// The title's image, when what is written above is there; 0: nothing is counted.
static BASE: AtomicUsize = AtomicUsize::new(0);
/// What a frame may take; none: as long as it takes.
static MOST: OnceLock<Option<Duration>> = OnceLock::new();
/// So many jobs in line wait no longer.
static LINE: AtomicUsize = AtomicUsize::new(MANY);
/// The frame of the last job, its nanoseconds and its textures so far.
static FRAME: AtomicU32 = AtomicU32::new(0);
static TIME: AtomicU64 = AtomicU64::new(0);
static TEXTURES: AtomicU32 = AtomicU32::new(0);
/// Since the last line: jobs, microseconds, textures, jobs left for the next frame, times too many were in line for that, times the card's memory was short.
static SUMS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
/// Since the last line: the most of one job, then of one frame: microseconds and textures.
static MOSTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Since the last line: the most frames a job was kept in line ([`late`]), and the most jobs in line behind one.
static WAITED: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
/// The last job that was left for the next frame; 0: it was taken.
static LEFT: AtomicUsize = AtomicUsize::new(0);
/// The jobs that were in line when a frame had had its time, and the first frame each of them might have begun in.
static HELD: Mutex<Vec<(usize, u32)>> = Mutex::new(Vec::new());

/// The milliseconds that are said, up to 1000. None, as long as it takes, for 0, for nothing and for what is no such number.
fn asked(value: Option<&str>) -> Option<Duration> {
    let said = value.and_then(|v| v.split(',').next()?.trim().parse::<f64>().ok()).filter(|ms| (0.0..=1000.0).contains(ms));
    said.map(|ms| Duration::from_secs_f64(ms / 1e3)).filter(|most| !most.is_zero())
}

/// How many jobs are too many in line: what stands behind the comma, 2 to 48. (The title has 64.)
fn many(value: Option<&str>) -> usize {
    value.and_then(|v| v.split(',').nth(1)?.trim().parse().ok()).filter(|n| (2..=48).contains(n)).unwrap_or(MANY)
}

/// What a frame has with so many jobs in line: once more the same for every eight.
fn has(most: Duration, line: usize) -> Duration {
    most * (1 + line as u32 / 8)
}

/// Has the frame had its time after `all`? Never while the title lets a job be larger than usual.
fn through(most: Option<Duration>, all: Duration, line: usize, largest: u32) -> bool {
    largest <= USUAL && most.is_some_and(|most| all >= has(most, line))
}

/// How many jobs are in line, and no more than are too many.
///
/// # Safety
/// As for [`leave`].
unsafe fn in_line(mut job: usize) -> usize {
    let (mut n, many) = (0, LINE.load(Relaxed));
    while job != 0 && n < many {
        n += 1;
        // SAFETY: the jobs' links, by the caller.
        job = unsafe { ((job + place::NEXT) as *const usize).read() };
    }
    n
}

/// Takes the title's image in, when its code is the one this knows.
pub(super) fn install(base: usize) -> Result<(), String> {
    for (at, bytes) in [(place::ASKS.0, &place::ASKS.1[..]), (place::AGAIN.0, &place::AGAIN.1[..])] {
        // SAFETY: the title's mapped code.
        if unsafe { std::slice::from_raw_parts((base + at) as *const u8, bytes.len()) } != bytes {
            return Err(format!("title+{at:#x} is another code: a frame asks for all levels that wait"));
        }
    }
    let said = std::env::var("LEONIDA_NATIVE_ASKED_FOR").ok();
    match *MOST.get_or_init(|| asked(said.as_deref())) {
        Some(most) => {
            LINE.store(many(said.as_deref()), Relaxed);
            tracing::info!("textures asked for: {most:?} a frame at the most, unless {} jobs are in line (LEONIDA_NATIVE_ASKED_FOR)", LINE.load(Relaxed));
        }
        None => tracing::info!("textures asked for: no limit, a frame takes all that wait and they are only counted (LEONIDA_NATIVE_ASKED_FOR=1: a millisecond a frame, the rest in the next)"),
    }
    // (One for each of the title's jobs, so that nobody makes it larger under the title's lock.)
    HELD.lock().unwrap_or_else(|e| e.into_inner()).reserve(64);
    BASE.store(base, Relaxed);
    Ok(())
}

/// What became of the job in line.
#[derive(Debug, PartialEq)]
enum Next {
    Nobody,
    Waits,
    TooMany,
    Short,
}

/// The first job in line does not begin before the frame after `frame`, unless the card's memory is `short`.
///
/// # Safety
/// 0, or the first of the title's jobs in line, which nobody changes meanwhile.
unsafe fn leave(first: usize, frame: u32, short: bool) -> Next {
    let Some(after) = frame.checked_add(1).filter(|_| first != 0) else { return Next::Nobody };
    // SAFETY: the job's fields, by the caller.
    unsafe {
        let from = (first + place::FROM) as *mut u32;
        if from.read() > frame {
            return Next::Nobody;
        }
        if short {
            return Next::Short;
        }
        if in_line(first) < LINE.load(Relaxed) {
            let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
            let mut job = first;
            while job != 0 {
                if held.iter().all(|(one, _)| *one != job) {
                    // (0 is no frame: a job that only loads. It might begin in this one.)
                    let may = ((job + place::FROM) as *const u32).read();
                    held.push((job, if may == 0 { frame } else { may }));
                }
                job = ((job + place::NEXT) as *const usize).read();
            }
            from.write(after);
            return Next::Waits;
        }
    }
    Next::TooMany
}

/// How many frames `job`, which begins in `frame`, stood in line behind a frame that had had its time.
fn late(job: usize, frame: u32) -> u32 {
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    held.iter().position(|(one, _)| *one == job).map_or(0, |at| frame.saturating_sub(held.swap_remove(at).1))
}

/// `job`, of so many textures and begun at `began`, is over; `first` is the first of those in line (0: nobody).
///
/// # Safety
/// The title's list of jobs in line, under its lock.
pub(super) unsafe fn over(job: usize, began: Instant, textures: u32, first: usize) {
    let base = BASE.load(Relaxed);
    if base == 0 {
        return;
    }
    // SAFETY: a number in the title's image.
    let frame = unsafe { AtomicU32::from_ptr((base + place::FRAME) as *mut u32) }.load(Relaxed);
    let took = began.elapsed();
    let ns = took.as_nanos() as u64;
    // (One thread at a time, under the title's lock.)
    if FRAME.swap(frame, Relaxed) != frame {
        TIME.store(0, Relaxed);
        TEXTURES.store(0, Relaxed);
    }
    let all = TIME.fetch_add(ns, Relaxed) + ns;
    let of_all = TEXTURES.fetch_add(textures, Relaxed) + textures;
    for (sum, more) in SUMS.iter().zip([1, ns / 1000, u64::from(textures)]) {
        sum.fetch_add(more, Relaxed);
    }
    for (most, one) in MOSTS.iter().zip([ns / 1000, u64::from(textures), all / 1000, u64::from(of_all)]) {
        most.fetch_max(one, Relaxed);
    }
    // SAFETY: by the caller.
    let (waited, line) = (late(job, frame), unsafe { in_line(first) });
    WAITED[0].fetch_max(waited, Relaxed);
    WAITED[1].fetch_max(line as u32, Relaxed);
    // SAFETY: as above.
    let largest = unsafe { AtomicU32::from_ptr((base + place::LARGEST) as *mut u32) }.load(Relaxed);
    let left = LEFT.compare_exchange(job, 0, Relaxed, Relaxed).is_ok();
    // SAFETY: a job of the title's, by the caller.
    if left && unsafe { ((job + place::FROM) as *const u32).read() } > frame {
        // (It was left for the next frame, and taken all the same: the title wants all of them now.)
        _ = SUMS[3].fetch_update(Relaxed, Relaxed, |left| left.checked_sub(1));
    }
    if through(MOST.get().copied().flatten(), Duration::from_nanos(all), line, largest) {
        // SAFETY: by the caller.
        match unsafe { leave(first, frame, crate::render::card_memory_short()) } {
            Next::Nobody => {}
            Next::Waits => {
                LEFT.store(first, Relaxed);
                SUMS[3].fetch_add(1, Relaxed);
            }
            Next::TooMany => _ = SUMS[4].fetch_add(1, Relaxed),
            Next::Short => _ = SUMS[5].fetch_add(1, Relaxed),
        }
    }
    if SUMS[0].load(Relaxed) >= 1000 {
        let [jobs, us, n, left, many, short] = SUMS.each_ref().map(|s| s.swap(0, Relaxed));
        let [job_us, job_n, frame_us, frame_n] = MOSTS.each_ref().map(|s| s.swap(0, Relaxed));
        tracing::info!(
            "textures asked for: {jobs} jobs, {n} textures, {:.1} ms; the longest job {:.1} ms, the largest {job_n}; the longest frame {:.1} ms, the largest {frame_n}; \
             {left} jobs left for the next frame, {many} times too many were in line for that and {short} times the card's memory was short; the longest wait {} frames, the longest line {}",
            us as f64 / 1e3,
            job_us as f64 / 1e3,
            frame_us as f64 / 1e3,
            WAITED[0].swap(0, Relaxed),
            WAITED[1].swap(0, Relaxed),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Who is held is one list for all: one test at a time.
    static ALONE: Mutex<()> = Mutex::new(());

    fn alone() -> std::sync::MutexGuard<'static, ()> {
        let alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        HELD.lock().unwrap_or_else(|e| e.into_inner()).clear();
        alone
    }

    #[repr(C)]
    struct Job {
        next: usize,
        rest: [u64; 16],
        from: u32,
        number: u32,
    }

    fn line(froms: &[u32]) -> Vec<Box<Job>> {
        let mut jobs: Vec<Box<Job>> = froms.iter().map(|&from| Box::new(Job { next: 0, rest: [7; 16], from, number: 7 })).collect();
        for i in 1..jobs.len() {
            let next = &raw const *jobs[i] as usize;
            jobs[i - 1].next = next;
        }
        jobs
    }

    fn leaves(jobs: &mut [Box<Job>], frame: u32) -> Next {
        // SAFETY: the jobs above, linked as the title links its own.
        unsafe { leave(jobs.first_mut().map_or(0, |job| &raw mut **job as usize), frame, false) }
    }

    #[test]
    fn asked_for_in_milliseconds() {
        assert_eq!(asked(Some(" 1.5 ")), Some(Duration::from_micros(1500)));
        assert_eq!(["1", "1,32"].map(|said| asked(Some(said))), [Some(Duration::from_millis(1)); 2]);
        assert_eq!(asked(Some("2,32")), Some(Duration::from_millis(2)));
        for (said, n) in [(None, MANY), (Some("1"), MANY), (Some("1, 8"), 8), (Some("1,1"), MANY), (Some("1,64"), MANY), (Some("1,x"), MANY)] {
            assert_eq!(many(said), n, "{said:?}");
        }
        for off in [Some("0"), Some("0.0"), Some(" 0,32")] {
            assert_eq!(asked(off), None, "{off:?}");
        }
        for nothing in [None, Some(""), Some("-1"), Some("nan"), Some("soon"), Some("2000"), Some(",32")] {
            assert_eq!(asked(nothing), None, "{nothing:?}");
        }
    }

    /// As the title has it: however long a frame took, the next job begins in it too. Only who is asked to leaves one for the next frame.
    #[test]
    fn nobody_is_left_for_the_next_frame_unless_that_is_asked_for() {
        let leaves = |said: Option<&str>, ms| through(asked(said), Duration::from_millis(ms), 3, USUAL);
        for said in [None, Some(""), Some(" "), Some("0"), Some("0,32")] {
            assert!(!leaves(said, 900), "{said:?}");
        }
        for said in [Some("1"), Some("1,32")] {
            assert!(leaves(said, 1) && !leaves(said, 0), "{said:?}");
        }
    }

    /// The whole way, with nothing said: a job took most of a second, and those in line behind it keep their numbers.
    #[test]
    fn a_long_job_leaves_nobody_behind_by_itself() {
        let _alone = alone();
        // (The title's image, as far as it is read: the largest job it allows, and behind that the frame's number. It stays, for the title's does.)
        let image = vec![0u32; (place::FRAME - place::LARGEST) / 4 + 1].leak();
        (image[0], *image.last_mut().unwrap()) = (USUAL, 9);
        let base = image.as_ptr() as usize - place::LARGEST;
        MOST.get_or_init(|| asked(None));
        let (mut jobs, ours) = (line(&[5, 4, 0]), line(&[5]));
        let began = Instant::now() - Duration::from_millis(900);
        BASE.store(base, Relaxed);
        // SAFETY: the jobs above, linked as the title links its own, and the image above.
        unsafe { over(&raw const *ours[0] as usize, began, 3, &raw mut *jobs[0] as usize) };
        BASE.store(0, Relaxed);
        assert_eq!((SUMS[0].load(Relaxed), SUMS[2].load(Relaxed)), (1, 3), "it is counted");
        assert_eq!(jobs.iter().map(|job| job.from).collect::<Vec<_>>(), [5, 4, 0]);
        assert_eq!(SUMS[3].load(Relaxed), 0, "nobody is left for the next frame");
        assert!(HELD.lock().unwrap().is_empty() && LEFT.load(Relaxed) == 0);
    }

    #[test]
    fn only_the_next_job_gets_another_number() {
        let _alone = alone();
        assert_eq!(std::mem::offset_of!(Job, from), place::FROM);
        let mut jobs = line(&[5, 4, 3]);
        assert_eq!(leaves(&mut jobs, 9), Next::Waits);
        assert_eq!(jobs.iter().map(|j| (j.from, j.number, j.rest == [7; 16])).collect::<Vec<_>>(), [(10, 7, true), (4, 7, true), (3, 7, true)]);
        assert_eq!(leaves(&mut jobs, 9), Next::Nobody, "it waits already");
        assert_eq!(leaves(&mut jobs, 10), Next::Waits);
        let at = |i: usize| &raw const *jobs[i] as usize;
        assert_eq!(late(at(1), 11), 7, "the one behind it: by its own number");
        assert_eq!(late(at(0), 11), 6, "the held one: by the number it came with");
        assert_eq!(late(at(0), 11), 0, "that is over");
        late(at(2), 11);
    }

    #[test]
    fn a_job_without_a_number_waits_from_the_frame_it_was_kept_in() {
        let _alone = alone();
        let mut jobs = line(&[0, 0, 12]);
        let at: Vec<usize> = jobs.iter().map(|job| &raw const **job as usize).collect();
        assert_eq!(late(at[0], 9), 0, "nobody was kept yet");
        assert_eq!(leaves(&mut jobs, 9), Next::Waits);
        assert_eq!(leaves(&mut jobs, 10), Next::Waits);
        assert_eq!(late(at[0], 11), 2);
        assert_eq!(late(at[1], 13), 4, "it stood behind the first");
        assert_eq!(late(at[2], 13), 1, "it might not have begun before 12");
        assert_eq!(late(at[1], 14), 0, "that is over");
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_title_looks_at_the_number_here() {
        let Some(file) = crate::engine::mapped::program() else { return };
        for (at, bytes) in [(place::ASKS.0, &place::ASKS.1[..]), (place::AGAIN.0, &place::AGAIN.1[..])] {
            assert_eq!(crate::engine::mapped::code(&file, at, bytes.len()), Some(bytes), "{at:#x}");
        }
    }

    #[test]
    fn nobody_waits_behind_a_black_picture() {
        let (ms, most) = (Duration::from_millis, Some(Duration::from_millis(1)));
        assert!(through(most, ms(1), 3, USUAL));
        assert!(!through(most, ms(1), 8, USUAL), "a long line has more");
        assert!(!through(most, ms(900), 3, 0x10_0000));
        assert!(!through(None, ms(900), 3, USUAL));
    }

    #[test]
    fn a_long_line_has_more_time() {
        let ms = Duration::from_millis;
        assert_eq!([0, 7, 8, 31].map(|n| has(ms(1), n)), [ms(1), ms(1), ms(2), ms(4)]);
        let jobs = line(&[1, 1, 1]);
        // SAFETY: the jobs above.
        assert_eq!(unsafe { (in_line(0), in_line(&raw const *jobs[0] as usize)) }, (0, 3));
    }

    #[test]
    fn nobody_waits_while_the_card_is_short() {
        let _alone = alone();
        let mut jobs = line(&[5, 4]);
        let first = &raw mut *jobs[0] as usize;
        // SAFETY: the jobs above.
        let leaves = |frame, short| unsafe { leave(first, frame, short) };
        assert_eq!(leaves(9, true), Next::Short);
        assert_eq!((jobs[0].from, late(first, 12)), (5, 0), "it begins when it would have");
        assert_eq!(leaves(9, false), Next::Waits);
        assert_eq!(leaves(9, true), Next::Nobody, "what waits already waits that one frame");
        // SAFETY: nobody is in line.
        assert_eq!(unsafe { leave(0, 9, true) }, Next::Nobody);
    }

    #[test]
    fn nobody_waits_when_there_are_many() {
        let _alone = alone();
        assert_eq!(leaves(&mut [], 9), Next::Nobody);
        assert_eq!(leaves(&mut line(&[1]), u32::MAX), Next::Nobody, "no frame behind the last");
        assert_eq!(leaves(&mut line(&[1; MANY - 1]), 9), Next::Waits);
        let mut many = line(&[1; MANY]);
        assert_eq!(leaves(&mut many, 9), Next::TooMany);
        assert_eq!(many[0].from, 1);
    }
}
