//! More pipelines than those of earlier runs, made while the game loads (`docs/PC_RENDER.md`, "Pipelines before play").
//!
//! [`super::ahead`] has what a run drew with and [`super::usual`] what runs usually draw with: some thousands of the 110,000 forms that are kept on disk.
//! Whoever drives somewhere new wants others, and a street full of them stands still for each: some milliseconds from disk, and far more when Windows is
//! busy with its file. So the rest of what may stay is filled too, the likeliest first ([`likely`]), as long as nobody plays.
//!
//! All of them cannot be there: the driver has 0.2 to 0.5 MB of ordinary memory for each. [`Preload::asked`] says how many are.
//!
//! In play nothing of this goes on: the driver makes pipelines slower the more threads ask it, and a draw may be one that asks.
use std::time::{Duration, Instant};

use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};

use super::ahead::{Wanted, in_order};
use super::desc::Pipeline;
use super::filling::Memory;
use super::frames;
use super::pipelines::{KEPT, kept_with};
use super::programs::Programs;

/// `0`: only what lists name. A number: so many states are there when all is made, if there is memory for them and so many may stay
/// (`LEONIDA_NATIVE_RENDER_PIPELINES`).
const VARIABLE: &str = "LEONIDA_NATIVE_PRELOAD";
/// What a state is counted with, a little more than it takes.
const EACH: u64 = 512 << 10;
/// Ordinary memory the game takes after its start, which is not given away; and of what the page file backs, more.
const GAME: u64 = 14 << 30;
const GAME_COMMIT: u64 = 18 << 30;
/// With less than this left nothing more is made, whatever was counted at the start.
const LEAST: Free = Free { ram: 4 << 30, commit: 6 << 30 };
/// So many places stay free by itself: play fills them, and nothing has to go for it.
const ROOM: usize = 2048;
/// So many are in the queue at a time: what is asked for meanwhile does not stand behind thousands, and memory is looked at in between.
const BATCH: usize = 256;
const LOOK: Duration = Duration::from_millis(5);
const LOOK_IN_PLAY: Duration = Duration::from_millis(250);

/// Bytes nobody has: of the PC's memory, and with the page file.
#[derive(Clone, Copy, Debug)]
struct Free {
    ram: u64,
    commit: u64,
}

impl Free {
    fn now() -> Option<(u64, Free)> {
        Memory::now().map(|m| (m.all, Free { ram: m.free, commit: m.promise }))
    }

    fn is_little(self) -> bool {
        self.ram < LEAST.ram || self.commit < LEAST.commit
    }
}

/// How many states are to be there when the game begins, what lists name among them. `total`: the PC's memory; `free`: what is left before anything is
/// made; `most`: how many stay.
fn limit(said: Option<&str>, total: u64, free: Free, most: usize) -> usize {
    if super::is_off(said) {
        return 0;
    }
    let room = (free.ram.saturating_sub(GAME).min(free.commit.saturating_sub(GAME_COMMIT)) / EACH) as usize;
    match said.and_then(|n| n.trim().parse::<usize>().ok()) {
        Some(n) => room.min(n).min(most),
        // (The smallest kind of PC stays as it is: its few places are for what it draws with.)
        None if kept_with(total) == KEPT => 0,
        None => room.min(most.saturating_sub(ROOM)),
    }
}

/// How many states this start has at the end, if there are so many; 0: none but those by name. `most`: how many stay.
pub(super) fn asked(most: usize) -> usize {
    let Some((total, free)) = Free::now() else { return 0 };
    let limit = limit(std::env::var(VARIABLE).ok().as_deref(), total, free, most);
    let gib = |bytes: u64| bytes as f64 / f64::from(1 << 30);
    tracing::info!("PC renderer: up to {limit} pipelines are made while the game loads: {:.1} of {:.1} GiB of memory are free, {:.1} with the page file", gib(free.ram), gib(total), gib(free.commit));
    limit
}

/// Asks for `wanted`, a batch after the other, for as long as it takes. While somebody plays it waits.
pub(super) fn fill(programs: &Programs, wanted: &[Wanted]) {
    // SAFETY: this thread's own priority.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    let (began, all) = (Instant::now(), wanted.len());
    let (mut low, mut played) = (false, false);
    feed(
        all,
        |some| wanted[some].iter().for_each(|(of, quad)| drop(programs.pipelines.prepare(of, *quad))),
        || {
            let plays = frames::somebody_plays();
            if plays && !std::mem::replace(&mut played, true) {
                tracing::info!("PC renderer: somebody plays: what is left of the pipelines made ahead waits for the next pause");
            }
            let short = Free::now().is_none_or(|(_, free)| free.is_little());
            if short && !std::mem::replace(&mut low, true) {
                tracing::info!("PC renderer: too little memory is left for more pipelines made ahead");
            }
            next(plays || short, programs.waiting() as usize)
        },
    );
    tracing::info!("PC renderer: {all} pipelines nothing was drawn with yet are made ahead, after {:.1} s", began.elapsed().as_secs_f64());
}

/// So many more now, or none, and how long to rest behind that. `stands`: somebody plays, or there is too little memory. `queued`: so many are not made yet.
fn next(stands: bool, queued: usize) -> (usize, Duration) {
    match stands {
        true => (0, LOOK_IN_PLAY),
        false if queued > BATCH => (0, LOOK),
        false => (BATCH, Duration::ZERO),
    }
}

/// Asks for all of `n`, as `next` says.
fn feed(n: usize, mut ask: impl FnMut(std::ops::Range<usize>), mut next: impl FnMut() -> (usize, Duration)) {
    let mut at = 0;
    while at < n {
        let (some, pause) = next();
        if some > 0 {
            let end = (at + some).min(n);
            ask(at..end);
            at = end;
        }
        if !pause.is_zero() {
            std::thread::sleep(pause);
        }
    }
}

/// The first `most` of `all` that are not among `named` (which were asked for), the likeliest first: compute pipelines, which the engine stands still
/// for one after the other; then what is made of programs something was drawn with, what has one of them, the forms of these with the quad mask, and the rest.
pub(super) fn likely(all: Vec<Pipeline>, named: Vec<Wanted>, most: usize) -> Vec<Wanted> {
    if most == 0 {
        return Vec::new();
    }
    let mut order = in_order(all, named);
    order.retain(|(kind, _)| *kind != 0);
    order.sort_by_key(|(kind, (of, _))| match kind {
        _ if of.compute.is_some() => 0,
        4 => 3,
        3 => 4,
        kind => *kind,
    });
    order.truncate(most);
    order.into_iter().map(|(_, of)| of).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::ahead::tests::{compute, of, pair};

    const GIB: u64 = 1 << 30;

    #[test]
    fn there_is_always_memory_left_for_the_game() {
        let free = |ram: u64, commit: u64| Free { ram: ram * GIB, commit: commit * GIB };
        // 16 GB: as before, and not even whoever asks for all of them runs out of it.
        assert_eq!(limit(None, 16 * GIB, free(11, 20), 4096), 0);
        assert_eq!(limit(Some("99999"), 16 * GIB, free(11, 40), 4096), 0);
        // 32 GB with little free, with much, and without a page file.
        assert_eq!(limit(None, 32 * GIB, free(15, 60), 8192), 2048);
        assert_eq!(limit(None, 32 * GIB, free(24, 60), 8192), 8192 - ROOM);
        assert_eq!(limit(None, 32 * GIB, free(24, 19), 8192), 2048);
        assert_eq!(limit(None, 64 * GIB, free(44, 100), 16_384), 16_384 - ROOM);
        assert_eq!(limit(Some(" 9000 "), 64 * GIB, free(44, 100), 16_384), 9000);
        assert_eq!(limit(Some("99999"), 64 * GIB, free(44, 100), 16_384), 16_384);
        assert_eq!(limit(Some("0"), 64 * GIB, free(44, 100), 16_384), 0);
    }

    #[test]
    fn nothing_goes_on_in_play() {
        assert_eq!(next(true, 0), (0, LOOK_IN_PLAY));
        assert_eq!([0, BATCH, BATCH + 1].map(|queued| next(false, queued)), [(BATCH, Duration::ZERO), (BATCH, Duration::ZERO), (0, LOOK)]);
    }

    #[test]
    fn each_is_asked_for_once_and_in_order() {
        let mut says = [(4, Duration::ZERO), (0, Duration::ZERO), (1, Duration::ZERO)].into_iter().cycle();
        let mut asked = Vec::new();
        feed(23, |some| asked.extend(some), || says.next().unwrap());
        assert_eq!(asked, (0..23).collect::<Vec<_>>());
        feed(0, |_| panic!("nothing"), || panic!("nothing"));
    }

    #[test]
    fn compute_pipelines_come_first_then_what_is_near() {
        let all: Vec<_> = [pair(8, 9), pair(1, 9), pair(1, 4), pair(3, 2), pair(1, 2), compute(7), compute(6)].map(|w| of(&w)).into();
        let named = vec![(of(&pair(1, 2)), false), (of(&pair(3, 4)), false), (of(&compute(6)), false)];
        let said = |most| likely(all.clone(), named.clone(), most).iter().map(|(p, _)| (p.compute.or(p.vertex).unwrap(), p.pixel.unwrap_or(0))).collect::<Vec<_>>();
        assert_eq!(said(9), [(7, 0), (1, 4), (3, 2), (1, 9), (8, 9)]);
        assert_eq!(said(2), [(7, 0), (1, 4)]);
        assert!(said(0).is_empty());
    }
}
