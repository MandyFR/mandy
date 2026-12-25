//! A title texture whose host copy was refused for want of memory is asked
//! for again.
//!
//! A change of the upscaler's quality in play has the title let its targets go
//! and make them anew at another size: for some seconds the card holds both,
//! past its budget, and Windows' commit runs out with it. In a player's log (an
//! RTX 5080 at 3840x2160, 32 GB of RAM) 276 textures were refused
//! (`E_OUTOFMEMORY`) within two seconds of such a change: shadow maps, the
//! lighting's volumes, targets of half the size. A refusal was for good, as one
//! of a format the host does not take: what draws into such a texture or reads
//! it went without until the title let it go, though the memory was back a
//! moment later.
//!
//! So a refusal for want of memory waits here ([`refused`]), and the submitting
//! thread asks again ([`due`], from `crate::descriptor::make_waiting`): a
//! quarter of a second later, then after each turn that met another refusal
//! twice as late, up to [`MOST_MS`]. A turn stops at its first refusal, so a
//! card that stays full is asked for one texture a turn. The slots written with
//! views of the texture wait for it like those of one not used yet.
//! `LEONIDA_TEXTURE_RETRY=0`: refused for good, as up to 2.1.4.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};

/// Why the host made no texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotMade {
    /// It does not take it (or is lost): not asked again.
    ForGood,
    /// The card or the system was full.
    ForRoom,
}

impl NotMade {
    pub(crate) fn of(error: Option<&windows::core::Error>) -> NotMade {
        match error {
            Some(e) if e.code().0 == crate::object::E_OUTOFMEMORY => NotMade::ForRoom,
            _ => NotMade::ForGood,
        }
    }
}

/// How a title texture's host copy stands while it is not made.
#[derive(Default)]
pub(super) struct Refusal(AtomicU8);

const NOT: u8 = 0;
const FOR_ROOM: u8 = 1;
const FOR_GOOD: u8 = 2;

impl Refusal {
    /// It was refused, and is not to be asked for by whoever uses it.
    pub(super) fn stands(&self) -> bool {
        self.0.load(Relaxed) != NOT
    }

    pub(super) fn for_good(&self) -> bool {
        self.0.load(Relaxed) == FOR_GOOD
    }

    fn set(&self, why: NotMade) {
        self.0.store(if why == NotMade::ForRoom { FOR_ROOM } else { FOR_GOOD }, Relaxed);
    }

    /// Asked for once more: it does not stand while the host is asked.
    pub(super) fn clear(&self) {
        self.0.store(NOT, Relaxed);
    }
}

/// The first wait, and the longest.
const FIRST_MS: u64 = 250;
const MOST_MS: u64 = 8_000;
/// The textures a turn asks for at most.
const MOST_A_TURN: usize = 32;
/// After this many turns in a row that met a refusal, a depth texture is taken
/// without its colour twin ([`Late::patient`]): 8 seconds or so.
const PATIENCE: u32 = 4;

/// The textures that wait, oldest first, and when they are asked for.
#[derive(Default)]
struct Late {
    textures: Vec<usize>,
    /// Not before this time (`crate::host::now_ms`).
    at: u64,
    /// Turns in a row that met a refusal.
    streak: u32,
    /// A turn is being taken: those it asks for are out of `textures`, which
    /// may be empty then with the shortage not over.
    turning: bool,
    /// Made and still refused since the last line.
    made: u32,
    since: u64,
}

impl Late {
    /// `texture` waits from `now` on. Whether it is the first of a shortage.
    fn refused(&mut self, texture: usize, now: u64) -> bool {
        let first = self.textures.is_empty() && !self.turning;
        if first {
            (self.at, self.streak, self.made, self.since) = (now + FIRST_MS, 0, 0, now);
        }
        if !self.textures.contains(&texture) {
            self.textures.push(texture);
        }
        first
    }

    /// Those to ask for at `now`, taken out until [`Late::turned`].
    fn turn(&mut self, now: u64) -> Vec<usize> {
        if self.textures.is_empty() || now < self.at {
            return Vec::new();
        }
        self.turning = true;
        self.textures.drain(..self.textures.len().min(MOST_A_TURN)).collect()
    }

    /// A turn made `made` textures; `left`: those it did not come to or that
    /// were refused again (`met`: it met a refusal).
    fn turned(&mut self, made: u32, left: Vec<usize>, met: bool, now: u64) {
        self.turning = false;
        self.made += made;
        self.textures.splice(0..0, left);
        if met {
            self.streak += 1;
            self.at = now + (FIRST_MS << self.streak.min(8)).min(MOST_MS);
        } else {
            self.streak = 0;
            self.at = now;
        }
    }

    /// The title let `texture` go: it waits no more. Whether none does.
    fn given_back(&mut self, texture: usize) -> bool {
        self.textures.retain(|&t| t != texture);
        self.textures.is_empty() && !self.turning
    }

    fn patient(&self) -> bool {
        self.streak < PATIENCE
    }
}

/// The textures of one kind that wait for room, with turns of their own.
pub(crate) struct Waits {
    late: Mutex<Late>,
    /// Whether any waits: read at every submission.
    any: AtomicBool,
    /// Their name in the log.
    what: &'static str,
}

impl Waits {
    pub(crate) const fn new(what: &'static str) -> Waits {
        let late = Late { textures: Vec::new(), at: 0, streak: 0, turning: false, made: 0, since: 0 };
        Waits { late: Mutex::new(late), any: AtomicBool::new(false), what }
    }

    fn late(&self) -> MutexGuard<'_, Late> {
        self.late.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `texture` (a number of the caller's for it) was refused for want of memory: it waits.
    pub(crate) fn refused(&self, texture: usize) {
        let mut late = self.late();
        let first = late.refused(texture, crate::host::now_ms());
        self.any.store(true, Relaxed);
        drop(late);
        if first {
            tracing::warn!(
                "{}: one was refused for want of memory; it is asked for again in a moment, as those refused after it \
                 (what they show is missing meanwhile)",
                self.what
            );
        }
    }

    /// The title let `texture` go. (One a turn has out just then is found gone by it.)
    fn given_back(&self, texture: usize) {
        let mut late = self.late();
        if late.given_back(texture) {
            self.any.store(false, Relaxed);
        }
    }

    /// Whether [`Waits::due`] has something to ask for.
    pub(crate) fn is_due(&self) -> bool {
        self.any.load(Relaxed) && {
            let late = self.late();
            !late.textures.is_empty() && crate::host::now_ms() >= late.at
        }
    }

    /// Asks for the textures that waited long enough, `ask` for each: whether it is there now, or gone from the title
    /// (`None`); one refused again notes itself first ([`Waits::refused`]). By one thread at a time.
    pub(crate) fn due(&self, mut ask: impl FnMut(usize) -> Option<bool>) {
        if !self.any.load(Relaxed) {
            return;
        }
        let textures = self.late().turn(crate::host::now_ms());
        if textures.is_empty() {
            return;
        }
        // (Not under the lock: one refused again notes itself.)
        let (mut made, mut met) = (0, false);
        let mut left = Vec::new();
        for texture in textures {
            if met {
                left.push(texture);
                continue;
            }
            match ask(texture) {
                Some(true) => made += 1,
                Some(false) => met = true,
                None => {}
            }
        }
        let now = crate::host::now_ms();
        let mut late = self.late();
        late.turned(made, left, met, now);
        if late.textures.is_empty() {
            self.any.store(false, Relaxed);
            tracing::info!(
                made = late.made,
                after_ms = now.saturating_sub(late.since),
                "{}: those refused for want of memory are there",
                self.what
            );
        }
    }
}

/// The host copies of the title's textures, by the address of the title's object.
static TARGETS: Waits = Waits::new("host textures");

/// `LEONIDA_TEXTURE_RETRY`.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_TEXTURE_RETRY"))
}

/// The host copy of title texture `texture` was not made for `why`: noted in
/// its `refusal`, and for want of memory it waits to be asked for again.
pub(super) fn refused(texture: usize, refusal: &Refusal, why: NotMade) {
    if why == NotMade::ForGood || !on() {
        refusal.set(NotMade::ForGood);
        return;
    }
    refusal.set(NotMade::ForRoom);
    TARGETS.refused(texture);
}

/// The title lets `texture` go, its `refusal` as it stands: the list is read for one that
/// waits in it alone.
pub(super) fn given_back(texture: usize, refusal: &Refusal) {
    if refusal.stands() && !refusal.for_good() {
        TARGETS.given_back(texture);
    }
}

/// Whether a depth texture whose colour twin found no room waits for it.
pub(super) fn patient() -> bool {
    on() && TARGETS.late().patient()
}

/// [`Waits::due`] for the host copies: by the submitting thread, before the
/// slots that wait for a texture are made.
pub(super) fn due(ask: impl FnMut(usize) -> Option<bool>) {
    TARGETS.due(ask);
}

/// The host refuses every texture asked for, for want of memory (tests, in a process of their own).
#[cfg(test)]
pub(crate) static FULL: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
std::thread_local! {
    /// What of a depth texture's colour twin the host refuses, that alone: 0 for none,
    /// [`TWIN`], [`THROUGH`] or [`PLANE`].
    pub(super) static NO_ROOM_FOR: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}
/// The twin itself; the buffer a stencil plane is copied through; the depth plane's twin.
#[cfg(test)]
pub(super) const TWIN: u8 = 1;
#[cfg(test)]
pub(super) const THROUGH: u8 = 2;
#[cfg(test)]
pub(super) const PLANE: u8 = 3;

#[cfg(test)]
pub(super) fn refuses() -> bool {
    FULL.load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_want_of_memory_is_asked_again() {
        use windows::Win32::Foundation::{E_INVALIDARG, E_OUTOFMEMORY};
        use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;
        let of = |code: windows::core::HRESULT| NotMade::of(Some(&code.into()));
        assert_eq!(of(E_OUTOFMEMORY), NotMade::ForRoom);
        assert_eq!(of(E_INVALIDARG), NotMade::ForGood);
        assert_eq!(of(DXGI_ERROR_DEVICE_REMOVED), NotMade::ForGood);
        assert_eq!(NotMade::of(None), NotMade::ForGood);
    }

    /// The textures of a change of quality, one to more than a turn takes: asked for a quarter of a second later, a card
    /// that stays full for one a turn, later each time, and said once; all of them once there is room; none is lost or
    /// asked for twice. (With no more than a turn takes, all are out of the list while they are asked for: one refused
    /// again is not the first of a new shortage.)
    #[test]
    fn those_refused_are_asked_for_until_there_is_room() {
        for many in [1, 2, MOST_A_TURN, MOST_A_TURN + 1, 70] {
            let mut late = Late::default();
            for texture in 1..=many {
                assert_eq!(late.refused(texture, 1000), texture == 1, "{many}: said once");
                assert!(!late.refused(texture, 1001));
            }
            assert!(late.turn(1249).is_empty());
            // Still full: one is asked for.
            let (mut now, mut waits) = (1250, Vec::new());
            for turn in 0..8 {
                let mut asked = late.turn(now);
                assert_eq!(asked.len(), many.min(MOST_A_TURN));
                let refused = asked.remove(0);
                assert!(!late.refused(refused, now), "{many}: said again at turn {turn}");
                late.turned(0, asked, true, now);
                assert_eq!(late.textures.len(), many, "none lost");
                assert_eq!(late.patient(), turn + 1 < PATIENCE, "{many}: turn {turn}");
                assert!(late.turn(late.at - 1).is_empty());
                waits.push(late.at - now);
                now = late.at;
            }
            assert_eq!(waits, [500, 1000, 2000, 4000, 8000, 8000, 8000, 8000], "{many}");
            // Room again: every submission takes some, until none waits.
            let mut made = Vec::new();
            while !late.textures.is_empty() {
                let asked = late.turn(now);
                made.extend(asked.iter().copied());
                late.turned(asked.len() as u32, Vec::new(), false, now);
            }
            made.sort_unstable();
            assert_eq!(made, (1..=many).collect::<Vec<_>>());
            assert_eq!((late.made as usize, late.since), (many, 1000));
            // The next shortage starts from the first wait.
            assert!(late.refused(5, 90_000), "{many}: a new one");
            assert_eq!((late.at, late.streak, late.made), (90_250, 0, 0));
        }
    }

    /// A depth texture whose colour twin never finds room is made without it in the end, as before there was a wait:
    /// alone in the list, 8 seconds after it was refused.
    #[test]
    fn a_depth_texture_does_not_wait_for_its_twin_for_ever() {
        let mut late = Late::default();
        late.refused(1, 0);
        for turn in 1..100 {
            let now = late.at;
            assert_eq!(late.turn(now), [1]);
            if !late.patient() {
                late.turned(1, Vec::new(), false, now);
                assert_eq!((turn, now), (PATIENCE + 1, 7750));
                return;
            }
            late.refused(1, now);
            late.turned(0, Vec::new(), true, now);
        }
        panic!("it waits still");
    }

    /// The title lets textures go while they wait, as a second change of quality does: the others
    /// keep their order and their time, and with none left there is nothing to ask for.
    #[test]
    fn a_texture_given_back_waits_no_more() {
        let waits = Waits::new("of a test");
        let of = |waits: &Waits| waits.late().textures.clone();
        (1..=5).for_each(|t| waits.refused(t));
        let at = waits.late().at;
        for (gone, left) in [(3, vec![1, 2, 4, 5]), (1, vec![2, 4, 5]), (9, vec![2, 4, 5])] {
            waits.given_back(gone);
            assert_eq!((of(&waits), waits.any.load(Relaxed), waits.late().at), (left, true, at));
        }
        // Out for a turn: those left are not all that waits.
        assert_eq!(waits.late().turn(at), [2, 4, 5]);
        waits.refused(2);
        waits.given_back(2);
        assert!(of(&waits).is_empty() && waits.any.load(Relaxed), "the turn's others may come back");
        waits.late().turned(0, vec![4, 5], true, at);
        waits.given_back(4);
        waits.given_back(5);
        assert!(of(&waits).is_empty() && !waits.any.load(Relaxed) && !waits.is_due());
        // The next one refused is the first of a new shortage.
        waits.refused(6);
        let late = waits.late();
        assert_eq!((late.textures.as_slice(), late.streak, late.at - late.since), (&[6][..], 0, FIRST_MS));
    }

    #[test]
    fn a_texture_refused_for_room_may_still_come() {
        let refusal = Refusal::default();
        assert!(!refusal.stands() && !refusal.for_good());
        refusal.set(NotMade::ForRoom);
        assert!(refusal.stands() && !refusal.for_good());
        refusal.clear();
        assert!(!refusal.stands());
        refusal.set(NotMade::ForGood);
        assert!(refusal.stands() && refusal.for_good());
    }
}
