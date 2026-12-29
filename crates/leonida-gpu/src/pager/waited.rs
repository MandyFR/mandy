//! Loads the title has asked for in vain for seconds are let in (`LEONIDA_STREAM_WAITED`, on; `0`: they stay refused).
//!
//! **What went wrong.** A full pool refuses a load whole and says nothing of when there will be room. The title asks
//! again at once, for all it was refused, and what memory comes back goes to whatever fits it first: a small load asked
//! for a moment ago goes ahead of a larger one that has stood there for a minute. On a console the budget is the one
//! the world was made for, and the title clears the room itself. Here the budget can be a good deal less, the player's
//! own (`stream_budget`) or a small card's automatic one, and where what the place itself needs fills it, nothing ever
//! leaves: the load is refused for ever. A mission's script that waits for a weapon's model then waits for ever with
//! it: the first robbery, a hand with no gun in it, and "hold to aim" that does nothing. Starting again changes nothing,
//! as the place fills the pool the same way.
//!
//! **What is done.** The layer keeps how long each load has been asked for without a pause ([`Waits`]). One asked for
//! [`LONG_MS`] gets the pool's budget raised by what it takes ([`raised`]) and its memory with it. The raise is never
//! past the title's own budget for the console, so on a card that has that one nothing changes. It goes [`ALWAYS`]
//! over the budget whatever the card and the PC have left, which is what a weapon and a mission's props take; further
//! only while the card's use stays under the layer's target with it and the PC is not short of memory ([`room`]).
//!
//! **Not for ever, though.** A loading screen ends when all it asked for is there. On a laptop with 16 GB of RAM,
//! 2 GiB of it free, a card with 800 MB to spare and 10 GB of commit left, 192 loads of 66 MB in all were refused for
//! minutes because the PC was short of RAM: the screen stayed black and the player took the game for hung. So while
//! nothing is played such a load is let in though the RAM is short, as long as Windows can still give memory, and after
//! [`LONGER_MS`] up to the card's whole budget. In play the RAM holds a load back for [`LONGER_MS`] at most, and what
//! comes in that way stays within [`IN_PLAY`] over the budget.
//!
//! As the title gives memory back the budget follows its use down again to where it was (`super::change`, or the elastic budget's
//! own steps). Nothing is lowered or left out for it, and a pool that refuses nothing for that long never sees it.
//!
//! **Which load.** The allocator is given a map: chunks and their sizes, no name and no owner. A load is known by them
//! alone, not by where its map lies: two loads of one shape count as one, and the first to ask again is let in.
//!
//! **The log** ([`line`]) says what was let in and how long it had waited, and what is still refused, for how long and
//! why: the figures a report of something that never comes must have.

use std::collections::HashMap;

use super::*;

/// How long a load is asked for in vain before it is let in, in milliseconds: longer than a full pool takes to turn
/// over while the title drives through the world, short enough that nobody takes it for a hang.
const LONG_MS: u64 = 2_000;
/// How long the PC's RAM, or the card's target on a loading screen, may hold one back, in milliseconds.
const LONGER_MS: u64 = 10_000;
/// A load not asked for again for this long is not waited for any more. (The title's streaming thread asks for all it
/// was refused many times a frame.)
const PAUSE_MS: u64 = 1_000;
/// How far over its budget the pool goes for them whatever is left on the card and in the PC.
const ALWAYS: u64 = 128 << 20;
/// And how far in play while the PC is short of RAM.
const IN_PLAY: u64 = 512 << 20;
/// What the raise leaves over the title's estimate: small chunks of the CPU and of the GPU never share a page, which
/// the estimate does not count.
const SPARE: u64 = 2 * PAGE as u64;
/// The most loads kept; past it those not asked for lately go, and a new one waits to be kept.
const MOST: usize = 4_096;
/// The shortest time between two lines, and how long a load has been refused before the line says so.
const SAID_EVERY_MS: u64 = 10_000;
const STILL_MS: u64 = 5_000;
/// The shortest time between two lines that have nothing but loads still refused.
const STILL_EVERY_MS: u64 = 60_000;

/// `LEONIDA_STREAM_WAITED`.
fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_STREAM_WAITED"))
}

/// Why a load was refused last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Why {
    /// The pool's budget.
    Budget,
    /// No place in the arena, or no pages from Windows.
    Room,
}

/// A load, as its map tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Load {
    shape: u64,
    /// Its chunks of the CPU and of the GPU.
    chunks: [u8; 2],
    pub(super) bytes: u64,
}

impl Load {
    /// `size(i)`: that of chunk `i`, the CPU's first.
    pub(super) fn new(chunks: [u8; 2], size: impl Fn(usize) -> u64) -> Load {
        let count = usize::from(chunks[0]) + usize::from(chunks[1]);
        let mut shape = u64::from(chunks[0]) << 8 | u64::from(chunks[1]);
        let mut bytes = 0u64;
        for i in 0..count {
            let size = size(i);
            bytes = bytes.wrapping_add(size);
            shape = (shape.rotate_left(5) ^ size).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
        Load {
            shape,
            chunks,
            bytes,
        }
    }
}

/// A load refused since `since`, asked for last at `last` (milliseconds), `asks` times.
#[derive(Clone, Copy, Debug)]
struct Wait {
    load: Load,
    since: u64,
    last: u64,
    asks: u64,
    why: Why,
}

/// What was let in since the last line: how many loads, their bytes, the longest wait, and the budget before the first
/// and after the last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LetIn {
    loads: u64,
    bytes: u64,
    longest_ms: u64,
    from: u64,
    to: u64,
}

/// The loads refused and not served since, by their shape.
#[derive(Default)]
pub(super) struct Waits {
    held: HashMap<u64, Wait>,
    let_in: LetIn,
    /// The bytes let in since the time beside them ([`Waits::lately`]).
    lately: (u64, u64),
    said: Option<u64>,
    still_said: Option<u64>,
}

impl Waits {
    /// `load` is asked for at `now` and there is no room by `why`: how long it has been so without a pause.
    fn refused(&mut self, load: Load, why: Why, now: u64) -> u64 {
        if let Some(w) = self.held.get_mut(&load.shape) {
            if now.saturating_sub(w.last) > PAUSE_MS {
                (w.since, w.asks) = (now, 0);
            }
            (w.last, w.why) = (now, why);
            w.asks += 1;
            return now - w.since;
        }
        if self.held.len() >= MOST {
            self.held
                .retain(|_, w| now.saturating_sub(w.last) <= PAUSE_MS);
        }
        if self.held.len() < MOST {
            self.held.insert(
                load.shape,
                Wait {
                    load,
                    since: now,
                    last: now,
                    asks: 1,
                    why,
                },
            );
        }
        0
    }

    /// The bytes let in in the second going on at `now`.
    fn lately(&mut self, now: u64) -> u64 {
        if now.saturating_sub(self.lately.0) >= 1_000 {
            self.lately = (now, 0);
        }
        self.lately.1
    }

    /// `load` was served: it waits no more.
    fn served(&mut self, load: Load) {
        self.held.remove(&load.shape);
    }

    /// The loads refused for [`STILL_MS`] and still asked for at `now`, and the one of them that has waited longest.
    fn still(&self, now: u64) -> Option<(usize, u64, Wait)> {
        // (`now` may be a moment older than what another thread noted.)
        let old = |at: u64| now.saturating_sub(at);
        let long = || {
            self.held
                .values()
                .filter(|w| old(w.last) <= PAUSE_MS && old(w.since) >= STILL_MS)
        };
        let longest = long().min_by_key(|w| (w.since, w.load.shape))?;
        Some((
            long().count(),
            long().map(|w| w.load.bytes).fold(0, u64::saturating_add),
            *longest,
        ))
    }

    /// What the log says at `now`, at most every [`SAID_EVERY_MS`], and every [`STILL_EVERY_MS`] of nothing but
    /// loads still refused.
    fn say(&mut self, now: u64) -> Option<(LetIn, Option<(usize, u64, Wait)>)> {
        // What the title gave up asking for is forgotten here at the latest.
        self.held
            .retain(|_, w| now.saturating_sub(w.last) <= PAUSE_MS);
        let over =
            |said: Option<u64>, every: u64| said.is_none_or(|at| now.saturating_sub(at) >= every);
        if self.held.is_empty() && self.let_in == LetIn::default()
            || !over(self.said, SAID_EVERY_MS)
        {
            return None;
        }
        let still = self
            .still(now)
            .filter(|_| over(self.still_said, STILL_EVERY_MS) || self.let_in.loads != 0);
        if self.let_in.loads == 0 && still.is_none() {
            return None;
        }
        self.said = Some(now);
        if still.is_some() {
            self.still_said = Some(now);
        }
        Some((std::mem::take(&mut self.let_in), still))
    }
}

/// Taken under the title's lock and the allocator's, and alone; nothing is taken under it.
static WAITS: Mutex<Option<Waits>> = Mutex::new(None);
/// Whether any load waits: read alone by the hand-outs of a pool with room.
static ANY: AtomicBool = AtomicBool::new(false);
/// The pool's budget as the start or the menu's choice left it, which a raise goes by, and the title's own; 0 of the
/// first: the title has its own.
static CHOSEN: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The pool's budget is `pool` by the start's choice or the menu's (0: the title's own), and `own` by the title's.
pub(super) fn budget_is(pool: u64, own: u64) {
    CHOSEN[0].store(pool, Relaxed);
    CHOSEN[1].store(own, Relaxed);
}

/// The budget that lets a load of `total` bytes (the title's estimate) in beside the `used` ones, for one that has
/// waited `waited` ms under a budget lowered to `base` from the title's `own`; `None`: refused as before. `room`: whether
/// the card and the PC have it, asked only past [`ALWAYS`].
fn raised(
    [used, total]: [u64; 2],
    [base, own]: [u64; 2],
    waited: u64,
    room: impl FnOnce() -> bool,
) -> Option<u64> {
    let needed = used.checked_add(total)?.checked_add(SPARE)?;
    let own = own & !0xFFFF;
    (waited >= LONG_MS && base != 0 && needed <= own && (needed <= base + ALWAYS || room()))
        .then_some(needed)
}

/// The time the waits are measured in, in milliseconds. (In a test an hour later than it is: a wait can then be told to
/// have begun before the clock did.)
fn now_ms() -> u64 {
    crate::host::now_us() / 1_000 + if cfg!(test) { 3_600_000 } else { 0 }
}

/// The PC and the card at the moment a load is asked for.
#[derive(Clone, Copy, Debug)]
struct Now {
    /// The PC is short of memory (`crate::ram::short`), and has commit left though (`crate::ram::commit_left`).
    short: bool,
    commit_left: bool,
    /// The title is in play: no loading screen, no menu (`crate::pipeline::in_play`).
    play: bool,
    /// The card's use, what the layer aims to stay under, and its budget (`crate::cardmem::Figures`).
    card: [u64; 3],
}

/// Whether there is room for a load that has waited `waited` ms past [`ALWAYS`]: for `bytes` more on the card, with the
/// pool `over` its chosen budget then (module comment).
fn room(waited: u64, bytes: u64, over: u64, now: Now) -> bool {
    let longer = waited >= LONGER_MS;
    let ram = !now.short || now.commit_left && (!now.play || longer && over <= IN_PLAY);
    let [used, target, budget] = now.card;
    let most = if longer && !now.play { budget } else { target };
    ram && used.saturating_add(bytes) <= most
}

/// [`room`] now.
fn has_room(waited: u64, bytes: u64, over: u64) -> bool {
    crate::cardmem::figures_last().is_some_and(|f| {
        let now = Now {
            short: crate::ram::short(),
            commit_left: crate::ram::commit_left(),
            play: crate::pipeline::in_play(),
            card: [f.used, f.target(), f.budget],
        };
        room(waited, bytes, over, now)
    })
}

/// `load`, of `total` bytes by the title's estimate, does not fit the budget (under the title's lock `t`): whether it
/// is let in, the budget raised for it.
pub(super) fn let_in(t: &Locked, load: Load, total: u64) -> bool {
    let mut waits = WAITS.lock().unwrap_or_else(|e| e.into_inner());
    let waits = waits.get_or_insert_default();
    ANY.store(true, Relaxed);
    let now = now_ms();
    let waited = waits.refused(load, Why::Budget, now);
    if waited < LONG_MS || !on() || lowered_for_room() {
        return false;
    }
    let (budget, bounds) = (t.budget(), [0, 1].map(|i| CHOSEN[i].load(Relaxed)));
    // The card shows what was let in some frames later: that of the last second is counted on it again.
    let lately = waits.lately(now);
    let over = t.used().saturating_add(total).saturating_sub(bounds[0]);
    let room = || has_room(waited, total.saturating_add(lately), over);
    let Some(next) = raised([t.used(), total], bounds, waited, room).filter(|&next| next > budget)
    else {
        return false;
    };
    waits.lately.1 = lately.saturating_add(total);
    t.set_budget(next);
    change::follow_down(bounds[0]);
    let l = &mut waits.let_in;
    if l.loads == 0 {
        l.from = budget;
    }
    l.loads += 1;
    l.bytes = l.bytes.saturating_add(total);
    l.longest_ms = l.longest_ms.max(waited);
    l.to = next;
    true
}

/// `load` was refused for want of a place or of pages.
pub(super) fn no_room(load: Load) {
    let mut waits = WAITS.lock().unwrap_or_else(|e| e.into_inner());
    ANY.store(true, Relaxed);
    waits
        .get_or_insert_default()
        .refused(load, Why::Room, now_ms());
}

/// A load was served; `load` is asked for only where any waits.
pub(super) fn served(load: impl FnOnce() -> Load) {
    if !ANY.load(Relaxed) {
        return;
    }
    let mut waits = WAITS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(waits) = waits.as_mut() {
        waits.served(load());
        ANY.store(!waits.held.is_empty(), Relaxed);
    }
}

/// The log's line (module comment), from the allocator's frame line.
pub(super) fn line() {
    let now = now_ms();
    let said = WAITS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
        .and_then(|w| w.say(now));
    let Some((let_in, still)) = said else { return };
    let (used, budget) = title_use();
    let card = crate::cardmem::figures_last().map(|f| [f.used, f.target()]);
    if let_in.loads != 0 {
        tracing::info!("{}", let_in_words(let_in));
    }
    if let Some((loads, bytes, longest)) = still {
        let words = still_words(
            loads,
            bytes,
            longest,
            now,
            [used, budget],
            card,
            crate::ram::commit_free(),
        );
        // (No pages from Windows is not the game's doing, nor the budget's.)
        if longest.why == Why::Room {
            tracing::warn!("{words}")
        } else {
            tracing::info!("{words}")
        }
    }
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / (1 << 20) as f64
}

fn loads(n: u64) -> String {
    if n == 1 {
        "1 load".to_owned()
    } else {
        format!("{n} loads")
    }
}

fn let_in_words(l: LetIn) -> String {
    format!(
        "streamed memory: {} of {:.1} MB in all, asked for in vain for {} s and more ({:.1} s the longest), let in over the \
         budget, raised from {} to {} MB for it until the title gives that back (LEONIDA_STREAM_WAITED)",
        loads(l.loads),
        mb(l.bytes),
        LONG_MS / 1_000,
        l.longest_ms as f64 / 1e3,
        l.from >> 20,
        l.to >> 20,
    )
}

fn still_words(
    n: usize,
    bytes: u64,
    longest: Wait,
    now: u64,
    [used, budget]: [u64; 2],
    card: Option<[u64; 2]>,
    commit: Option<u64>,
) -> String {
    let why = match longest.why {
        Why::Budget => {
            let card = card.map_or_else(String::new, |[used, target]| {
                format!(
                    "; the card has {} MB in use of a target of {}",
                    used >> 20,
                    target >> 20
                )
            });
            format!(
                "for the title's budget ({} MB in use of {}{card})",
                used >> 20,
                budget >> 20
            )
        }
        Why::Room => {
            let left = commit.map_or_else(
                || "not known".to_owned(),
                |left| format!("{} MB", left >> 20),
            );
            format!(
                "for want of pages from Windows or of a place for them (memory Windows can still give: {left})"
            )
        }
    };
    format!(
        "streamed memory: {} of {:.1} MB in all refused for {} s and more and still asked for; the longest for {:.0} s, \
         asked for {} times: {:.2} MB in {} chunks of the processor's and {} of the card's, {why}. What never comes \
         into the game (a weapon, a mission's prop, a building) may be among them",
        loads(n as u64),
        mb(bytes),
        STILL_MS / 1_000,
        now.saturating_sub(longest.since) as f64 / 1e3,
        longest.asks,
        mb(longest.load.bytes),
        longest.load.chunks[0],
        longest.load.chunks[1],
    )
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn load(sizes: &[u64]) -> Load {
        Load::new([1, sizes.len() as u8 - 1], |i| sizes[i])
    }

    /// Nothing waits, with the title's budget `own` lowered to `base`.
    pub(crate) fn start_over(base: u64, own: u64) {
        *WAITS.lock().unwrap_or_else(|e| e.into_inner()) = None;
        ANY.store(false, Relaxed);
        budget_is(base, own);
        change::follow_down(0);
    }

    /// As if everything that waits had begun to [`LONG_MS`] earlier.
    pub(crate) fn have_waited_long() {
        let mut waits = WAITS.lock().unwrap_or_else(|e| e.into_inner());
        for wait in waits.iter_mut().flat_map(|waits| waits.held.values_mut()) {
            wait.since -= LONG_MS;
        }
    }

    pub(crate) fn waiting() -> usize {
        WAITS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map_or(0, |waits| waits.held.len())
    }

    #[test]
    fn a_load_waits_from_its_first_refusal_and_anew_after_a_pause() {
        let mut waits = Waits::default();
        let (gun, wall) = (load(&[8 << 10, 3 * MB]), load(&[8 << 10, 9 * MB]));
        assert_ne!(gun.shape, wall.shape);
        assert_eq!(waits.refused(gun, Why::Budget, 1_000), 0);
        assert_eq!(waits.refused(wall, Why::Budget, 2_500), 0);
        assert_eq!(waits.refused(gun, Why::Budget, 2_000), 1_000);
        assert_eq!(waits.refused(gun, Why::Budget, 3_000), 2_000);
        // Not asked for in over a second: another wait.
        assert_eq!(waits.refused(gun, Why::Budget, 4_001), 0);
        assert_eq!(waits.refused(gun, Why::Budget, 4_500), 499);
        waits.served(gun);
        assert_eq!(
            waits.refused(gun, Why::Budget, 4_600),
            0,
            "served since: another load of its shape"
        );
        assert_eq!(waits.held.len(), 2);
        // What was let in counts for a second.
        assert_eq!(waits.lately(5_000), 0);
        waits.lately.1 = 7;
        assert_eq!((waits.lately(5_999), waits.lately(6_000)), (7, 0));
    }

    #[test]
    fn the_loads_kept_are_bounded_and_the_old_ones_go_first() {
        let mut waits = Waits::default();
        for i in 0..2 * MOST as u64 {
            waits.refused(load(&[i + 1]), Why::Budget, 0);
        }
        assert_eq!(waits.held.len(), MOST);
        // The first is asked for again; the others are not, and make room.
        waits.refused(load(&[1]), Why::Budget, 900);
        waits.refused(load(&[1 << 40]), Why::Budget, 1_500);
        assert_eq!(waits.held.len(), 2);
        assert_eq!(waits.refused(load(&[1]), Why::Budget, 1_600), 1_600);
    }

    #[test]
    fn a_long_wait_raises_a_lowered_budget_by_what_the_load_takes() {
        let (base, own) = (2_000 * MB, 6_236 * MB);
        let to = |used: u64, total: u64, waited, room: bool| {
            raised([used, total], [base, own], waited, || room)
        };
        assert_eq!(to(2_000 * MB, 3 * MB, LONG_MS - 1, true), None, "not yet");
        assert_eq!(
            to(2_000 * MB, 3 * MB, LONG_MS, false),
            Some(2_003 * MB + SPARE),
            "a full card has that much too"
        );
        // Past what is always given, by the card and the PC.
        assert_eq!(to(2_126 * MB, 3 * MB, LONG_MS, false), None);
        assert_eq!(
            to(2_126 * MB, 3 * MB, LONG_MS, true),
            Some(2_129 * MB + SPARE)
        );
        // Never past the title's own, and nothing where the budget is the title's own already.
        assert_eq!(to(6_234 * MB, 3 * MB, 60_000, true), None);
        assert_eq!(
            raised([6_000 * MB, 3 * MB], [0, own], 60_000, || true),
            None
        );
        assert_eq!(
            raised([u64::MAX - MB, 3 * MB], [base, own], 60_000, || true),
            None,
            "a garbage estimate"
        );
    }

    /// A loading screen ends only when all is there. (The figures are those of a player's laptop: it stood for minutes.)
    #[test]
    fn a_loading_screen_is_not_held_for_ever_by_a_pc_short_of_ram() {
        let loading = Now { short: true, commit_left: true, play: false, card: [3_585 * MB, 4_393 * MB, 4_686 * MB] };
        let (load, over) = (22 * MB, 150 * MB);
        assert!(room(LONG_MS, load, over, loading));
        assert!(!room(60_000, load, over, Now { commit_left: false, ..loading }), "Windows has nothing left to give");
        // In play the RAM holds it back a while, and never lets much in.
        let play = Now { play: true, ..loading };
        assert!(!room(LONGER_MS - 1, load, over, play) && room(LONGER_MS, load, over, play));
        assert!(room(LONGER_MS, load, IN_PLAY, play) && !room(60_000, load, IN_PLAY + 1, play));
        assert!(room(LONG_MS, load, 2 * IN_PLAY, Now { short: false, ..play }), "with RAM to spare as before");
        // A card at its target: a loading screen may take the rest of the budget, later; play does not.
        let full = |now: Now| Now { card: [4_380 * MB, 4_393 * MB, 4_686 * MB], ..now };
        assert!(!room(LONGER_MS - 1, load, over, full(loading)) && room(LONGER_MS, load, over, full(loading)));
        assert!(!room(60_000, load, over, full(play)));
        assert!(!room(60_000, 400 * MB, over, full(loading)), "never past the budget");
    }

    #[test]
    fn the_line_says_what_was_let_in_and_what_still_waits() {
        let mut waits = Waits::default();
        assert!(waits.say(0).is_none());
        let gun = load(&[8 << 10, 3 * MB]);
        for now in (0..=9_000).step_by(500) {
            waits.refused(gun, Why::Budget, now);
        }
        waits.refused(load(&[MB]), Why::Budget, 8_000);
        let (let_in, still) = waits.say(9_000).expect("nine seconds");
        assert_eq!(let_in, LetIn::default());
        let (n, bytes, longest) = still.unwrap();
        assert_eq!(
            (n, bytes, longest.load, longest.asks),
            (1, gun.bytes, gun, 19)
        );
        let line = still_words(
            n,
            bytes,
            longest,
            9_000,
            [2_000 * MB, 2_000 * MB],
            Some([6_000 * MB, 6_121 * MB]),
            None,
        );
        for said in [
            "1 load of 3.0 MB",
            "for 9 s",
            "asked for 19 times",
            "1 chunks of the processor's and 1 of the card's",
            "2000 MB in use of 2000",
            "6000 MB in use of a target of 6121",
        ] {
            assert!(line.contains(said), "{said}: {line}");
        }
        assert!(!line.contains("  "), "{line}");
        let line = still_words(
            n,
            bytes,
            Wait {
                why: Why::Room,
                ..longest
            },
            9_000,
            [0; 2],
            None,
            Some(700 * MB),
        );
        assert!(line.contains("Windows can still give: 700 MB"), "{line}");
        // Said again a minute later, or with something let in.
        waits.refused(gun, Why::Budget, 9_900);
        waits.refused(gun, Why::Budget, 10_800);
        assert!(waits.say(10_800).is_none());
        waits.let_in = LetIn {
            loads: 2,
            bytes: 5 * MB,
            longest_ms: 2_300,
            from: 2_000 * MB,
            to: 2_005 * MB,
        };
        for now in (11_000..=19_500).step_by(500) {
            waits.refused(gun, Why::Budget, now);
        }
        assert!(waits.say(18_999).is_none());
        let (let_in, still) = waits.say(19_500).unwrap();
        assert!(still.is_some());
        let line = let_in_words(let_in);
        assert!(
            line.contains("2 loads of 5.0 MB")
                && line.contains("2.3 s the longest")
                && line.contains("from 2000 to 2005 MB"),
            "{line}"
        );
        assert_eq!(waits.let_in, LetIn::default(), "once");
    }
}
