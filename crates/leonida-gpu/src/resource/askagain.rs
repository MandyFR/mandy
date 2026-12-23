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
pub(super) enum NotMade {
    /// It does not take it (or is lost): not asked again.
    ForGood,
    /// The card or the system was full.
    ForRoom,
}

impl NotMade {
    pub(super) fn of(error: Option<&windows::core::Error>) -> NotMade {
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
const PATIENCE: u32 = 5;

/// The textures that wait, oldest first, and when they are asked for.
#[derive(Default)]
struct Late {
    textures: Vec<usize>,
    /// Not before this time (`crate::host::now_ms`).
    at: u64,
    /// Turns in a row that met a refusal.
    streak: u32,
    /// Made and still refused since the last line.
    made: u32,
    since: u64,
}

impl Late {
    fn refused(&mut self, texture: usize, now: u64) {
        if self.textures.is_empty() {
            (self.at, self.streak, self.made, self.since) = (now + FIRST_MS, 0, 0, now);
        }
        if !self.textures.contains(&texture) {
            self.textures.push(texture);
        }
    }

    /// Those to ask for at `now`, taken out.
    fn turn(&mut self, now: u64) -> Vec<usize> {
        if self.textures.is_empty() || now < self.at {
            return Vec::new();
        }
        self.textures.drain(..self.textures.len().min(MOST_A_TURN)).collect()
    }

    /// A turn made `made` textures; `left`: those it did not come to or that
    /// were refused again (`met`: it met a refusal).
    fn turned(&mut self, made: u32, left: Vec<usize>, met: bool, now: u64) {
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

    fn patient(&self) -> bool {
        self.streak < PATIENCE
    }
}

static LATE: Mutex<Late> = Mutex::new(Late { textures: Vec::new(), at: 0, streak: 0, made: 0, since: 0 });
/// Whether any waits: read at every submission.
static ANY: AtomicBool = AtomicBool::new(false);

fn late() -> MutexGuard<'static, Late> {
    LATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn on() -> bool {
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
    let mut late = late();
    let first = late.textures.is_empty();
    late.refused(texture, crate::host::now_ms());
    ANY.store(true, Relaxed);
    drop(late);
    if first {
        tracing::warn!(
            "host textures: one was refused for want of memory; it is asked for again in a moment, as those refused \
             after it (what they show is missing meanwhile)"
        );
    }
}

/// Whether a depth texture whose colour twin found no room waits for it.
pub(super) fn patient() -> bool {
    on() && late().patient()
}

/// Asks for the textures that waited long enough, `ask` for each: whether it is
/// there now, or gone from the title (`None`). By the submitting thread, before
/// the slots that wait for a texture are made.
pub(super) fn due(mut ask: impl FnMut(usize) -> Option<bool>) {
    if !ANY.load(Relaxed) {
        return;
    }
    let textures = late().turn(crate::host::now_ms());
    if textures.is_empty() {
        return;
    }
    // (Not under the lock: one refused again notes itself, `refused`.)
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
    let mut late = late();
    late.turned(made, left, met, now);
    if late.textures.is_empty() {
        ANY.store(false, Relaxed);
        tracing::info!(
            made = late.made,
            after_ms = now.saturating_sub(late.since),
            "host textures: those refused for want of memory are there"
        );
    }
}

#[cfg(test)]
std::thread_local! {
    /// The host refuses every texture asked for on this thread for want of
    /// memory (tests).
    pub(super) static FULL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(super) fn refuses() -> bool {
    FULL.with(std::cell::Cell::get)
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

    /// The textures of a change of quality: asked for a quarter of a second later, all of them once there is room,
    /// a card that stays full for one a turn, later each time; none is lost or asked for twice.
    #[test]
    fn those_refused_are_asked_for_until_there_is_room() {
        let mut late = Late::default();
        for texture in 1..=70 {
            late.refused(texture, 1000);
            late.refused(texture, 1001);
        }
        assert!(late.turn(1249).is_empty());
        // Still full: one is asked for.
        let (mut now, mut waits) = (1250, Vec::new());
        for turn in 0..8 {
            let mut asked = late.turn(now);
            assert_eq!(asked.len(), MOST_A_TURN);
            let refused = asked.remove(0);
            late.refused(refused, now);
            late.turned(0, asked, true, now);
            assert_eq!(late.textures.len(), 70, "none lost");
            assert_eq!(late.patient(), turn + 1 < PATIENCE);
            assert!(late.turn(late.at - 1).is_empty());
            waits.push(late.at - now);
            now = late.at;
        }
        assert_eq!(waits, [500, 1000, 2000, 4000, 8000, 8000, 8000, 8000]);
        // Room again: every submission takes some, until none waits.
        let mut made = Vec::new();
        while !late.textures.is_empty() {
            let asked = late.turn(now);
            made.extend(asked.iter().copied());
            late.turned(asked.len() as u32, Vec::new(), false, now);
        }
        made.sort_unstable();
        assert_eq!(made, (1..=70).collect::<Vec<_>>());
        assert_eq!(late.made, 70);
        // The next shortage starts from the first wait.
        late.refused(5, 90_000);
        assert_eq!((late.at, late.streak, late.made), (90_250, 0, 0));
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
