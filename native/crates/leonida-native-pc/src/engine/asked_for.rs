//! How long a frame may ask for the levels of textures: a millisecond (`LEONIDA_NATIVE_ASKED_FOR=<ms a frame>[,<jobs>]`; 0: as long as it takes).
//!
//! The title gathers the textures that change their levels in jobs. `tex_mip_jobs_finish_q` 0x144FD22D0 takes those that wait, the oldest first, and
//! `tex_mip_residency_update_q` ([`super::textures`]) gives the old levels up, makes the textures and asks for the reads. After a turn several wait, and one
//! frame pays for all.
//!
//! Every job has the number of the frame it may begin in, and the title stops at the first whose frame is not there yet. So when a frame has had its time, the
//! next job gets the next frame's number, and the title stops by its own rule. The order stays. The time is looked at behind a job, so that one goes in every
//! frame at the least. Who wants all of them now does not look at the number.
//!
//! The longer the line, the more time a frame has ([`has`]), and with so many jobs in it nobody waits ([`MANY`], unless it is said).
//!
//! While the title loads behind a black picture it lets a job have any number of textures; nobody waits then either.
//!
//! (Origin: `native/NOTICE.md`.)

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

mod place {
    /// The title's number of this frame.
    pub const FRAME: usize = 0xA94_37AC;
    /// How many textures a job of the title's may have: [`super::USUAL`], and 1,048,576 while it loads behind a black picture.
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

/// What a frame may take, unless it is said. In six drives on an RTX 5090 28 to 37 long frames came from here without it, and 4 to 6 with it.
const SHORT: Duration = Duration::from_millis(1);

/// So many jobs in line wait no longer: the title has 64, and changes no texture's levels without a free one. (In those drives 17 were the most.)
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
/// Since the last line: jobs, microseconds, textures, jobs left for the next frame, times too many were in line for that.
static SUMS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
/// Since the last line: the most of one job, then of one frame: microseconds and textures.
static MOSTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Since the last line: the most frames a job began later than it might have, and the most jobs in line behind one.
static WAITED: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
/// The job that was last given another number, and the one it had.
static HELD: (AtomicUsize, AtomicU32) = (AtomicUsize::new(0), AtomicU32::new(0));

/// The milliseconds that are said, up to 1000; 0 is none, as long as it takes. What is no such number says nothing.
fn asked(value: Option<&str>) -> Option<Duration> {
    match value.and_then(|v| v.split(',').next()?.trim().parse::<f64>().ok()).filter(|ms| (0.0..=1000.0).contains(ms)) {
        None => Some(SHORT),
        Some(ms) => Some(Duration::from_secs_f64(ms / 1e3)).filter(|most| !most.is_zero()),
    }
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
        None => tracing::info!("textures asked for: a frame takes all that wait, as LEONIDA_NATIVE_ASKED_FOR says"),
    }
    BASE.store(base, Relaxed);
    Ok(())
}

/// A texture's last change: from how many levels to how many, and when.
type Changes = HashMap<u64, (u8, u8, Instant)>;
static LAST: Mutex<Option<Changes>> = Mutex::new(None);
/// So soon back to the levels it had: made and read for nothing.
const SOON: Duration = Duration::from_secs(2);
/// Since the last line: textures that come anew, get more levels, get fewer, stay; of them those back to the levels they had, by more and by fewer.
static WAYS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// Which of [`WAYS`] a change is, and whether it goes back on the last one.
fn way(last: &mut Changes, texture: u64, from: u8, to: u8, now: Instant) -> (usize, bool) {
    let way = match (from, to) {
        (0, _) => 0,
        _ if to > from => 1,
        _ if to < from => 2,
        _ => 3,
    };
    let before = last.insert(texture, (from, to, now));
    (way, from != to && before.is_some_and(|(had, _, at)| had == to && now.duration_since(at) < SOON))
}

/// The title asks for this texture with `to` levels, and it has `from` (0: none).
pub(super) fn changes(texture: u64, from: u8, to: u8, now: Instant) {
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let (way, back) = way(last.get_or_insert_default(), texture, from, to, now);
    WAYS[way].fetch_add(1, Relaxed);
    if back {
        WAYS[if to > from { 4 } else { 5 }].fetch_add(1, Relaxed);
    }
}

/// What became of the job in line.
#[derive(Debug, PartialEq)]
enum Next {
    Nobody,
    Waits,
    TooMany,
}

/// The first job in line does not begin before the frame after `frame`.
///
/// # Safety
/// 0, or the first of the title's jobs in line, which nobody changes meanwhile.
unsafe fn leave(first: usize, frame: u32) -> Next {
    let Some(after) = frame.checked_add(1).filter(|_| first != 0) else { return Next::Nobody };
    // SAFETY: the job's fields, by the caller.
    unsafe {
        let from = (first + place::FROM) as *mut u32;
        if from.read() > frame {
            return Next::Nobody;
        }
        if in_line(first) < LINE.load(Relaxed) {
            if HELD.0.swap(first, Relaxed) != first {
                HELD.1.store(from.read(), Relaxed);
            }
            from.write(after);
            return Next::Waits;
        }
    }
    Next::TooMany
}

/// How many frames later than it might have `job` begins in `frame`. (0 is no frame.)
///
/// # Safety
/// A job of the title's.
unsafe fn late(job: usize, frame: u32) -> u32 {
    let held = HELD.0.load(Relaxed) == job;
    if held {
        HELD.0.store(0, Relaxed);
    }
    // SAFETY: by the caller.
    match if held { HELD.1.load(Relaxed) } else { unsafe { ((job + place::FROM) as *const u32).read() } } {
        0 => 0,
        from => frame.saturating_sub(from),
    }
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
    let (waited, line) = unsafe { (late(job, frame), in_line(first)) };
    WAITED[0].fetch_max(waited, Relaxed);
    WAITED[1].fetch_max(line as u32, Relaxed);
    // SAFETY: as above.
    let largest = unsafe { AtomicU32::from_ptr((base + place::LARGEST) as *mut u32) }.load(Relaxed);
    if through(MOST.get().copied().flatten(), Duration::from_nanos(all), line, largest) {
        // SAFETY: by the caller.
        match unsafe { leave(first, frame) } {
            Next::Nobody => {}
            Next::Waits => _ = SUMS[3].fetch_add(1, Relaxed),
            Next::TooMany => _ = SUMS[4].fetch_add(1, Relaxed),
        }
    }
    if SUMS[0].load(Relaxed) >= 1000 {
        let [jobs, us, n, left, many] = SUMS.each_ref().map(|s| s.swap(0, Relaxed));
        let [job_us, job_n, frame_us, frame_n] = MOSTS.each_ref().map(|s| s.swap(0, Relaxed));
        tracing::info!(
            "textures asked for: {jobs} jobs, {n} textures, {:.1} ms; the longest job {:.1} ms, the largest {job_n}; the longest frame {:.1} ms, the largest {frame_n}; \
             {left} jobs left for the next frame, {many} times too many were in line for that; the longest wait {} frames, the longest line {}",
            us as f64 / 1e3,
            job_us as f64 / 1e3,
            frame_us as f64 / 1e3,
            WAITED[0].swap(0, Relaxed),
            WAITED[1].swap(0, Relaxed),
        );
        let [new, more, fewer, same, back_up, back_down] = WAYS.each_ref().map(|s| s.swap(0, Relaxed));
        let known = LAST.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or(0, HashMap::len);
        tracing::info!(
            "textures asked for: {new} new, {more} with more levels, {fewer} with fewer, {same} the same; back within two seconds to what they had: \
             {back_up} by more, {back_down} by fewer; {known} textures seen so far"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Who is held is one number for all: one test at a time.
    static ALONE: Mutex<()> = Mutex::new(());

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
        unsafe { leave(jobs.first_mut().map_or(0, |job| &raw mut **job as usize), frame) }
    }

    #[test]
    fn asked_for_in_milliseconds() {
        assert_eq!(asked(Some(" 1.5 ")), Some(Duration::from_micros(1500)));
        assert_eq!(asked(Some("2,32")), Some(Duration::from_millis(2)));
        for (said, n) in [(None, MANY), (Some("1"), MANY), (Some("1, 8"), 8), (Some("1,1"), MANY), (Some("1,64"), MANY), (Some("1,x"), MANY)] {
            assert_eq!(many(said), n, "{said:?}");
        }
        for off in [Some("0"), Some("0.0"), Some(" 0,32")] {
            assert_eq!(asked(off), None, "{off:?}");
        }
        for nothing in [None, Some(""), Some("-1"), Some("nan"), Some("soon"), Some("2000"), Some(",32")] {
            assert_eq!(asked(nothing), Some(SHORT), "{nothing:?}");
        }
    }

    #[test]
    fn who_goes_back_soon_is_known() {
        let (mut last, t0) = (Changes::new(), Instant::now());
        let at = |ms| t0 + Duration::from_millis(ms);
        assert_eq!(way(&mut last, 7, 0, 3, at(0)), (0, false));
        assert_eq!(way(&mut last, 7, 3, 5, at(10)), (1, false));
        assert_eq!(way(&mut last, 7, 5, 3, at(900)), (2, true));
        assert_eq!(way(&mut last, 8, 5, 3, at(900)), (2, false), "another texture");
        assert_eq!(way(&mut last, 7, 3, 5, at(3000)), (1, false), "too late");
        assert_eq!(way(&mut last, 7, 5, 4, at(3001)), (2, false), "another size");
        assert_eq!(way(&mut last, 7, 4, 4, at(3002)), (3, false));
    }

    #[test]
    fn only_the_next_job_gets_another_number() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(std::mem::offset_of!(Job, from), place::FROM);
        let mut jobs = line(&[5, 4, 3]);
        assert_eq!(leaves(&mut jobs, 9), Next::Waits);
        assert_eq!(jobs.iter().map(|j| (j.from, j.number, j.rest == [7; 16])).collect::<Vec<_>>(), [(10, 7, true), (4, 7, true), (3, 7, true)]);
        assert_eq!(leaves(&mut jobs, 9), Next::Nobody, "it waits already");
        assert_eq!(leaves(&mut jobs, 10), Next::Waits);
        let at = |i: usize| &raw const *jobs[i] as usize;
        // SAFETY: the jobs above.
        unsafe {
            assert_eq!(late(at(1), 11), 7, "the one behind it: by its own number");
            assert_eq!(late(at(0), 11), 6, "the held one: by the number it came with");
            assert_eq!(late(at(0), 11), 0, "that is over");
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
    fn nobody_waits_when_there_are_many() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(leaves(&mut [], 9), Next::Nobody);
        assert_eq!(leaves(&mut line(&[1]), u32::MAX), Next::Nobody, "no frame behind the last");
        assert_eq!(leaves(&mut line(&[1; MANY - 1]), 9), Next::Waits);
        let mut many = line(&[1; MANY]);
        assert_eq!(leaves(&mut many, 9), Next::TooMany);
        assert_eq!(many[0].from, 1);
    }
}
