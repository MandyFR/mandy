//! How often textures change their detail while they are short of room, and for nothing.
//!
//! While textures are over their budget the engine goes through all it shows (title+0x1B2CD0; docs/PC_SYSTEM.md, "The budgets are kept to"), and gives
//! levels away until the room is used up. What one pass gives the next may take back, and give again: each time the texture is asked for anew. Here it is
//! counted, where the pass weighs a texture (title+0x3E43210, whose one caller it is): how many came to another level than they had in the pass before,
//! and how many of them went back to what they had less than ten seconds ago. What changes as the camera moves is among them; of those that went back the
//! log also says for how many the use was the same both times, and those changed for nothing. It says so every half minute, if something changed. Nothing
//! else is touched: what the engine hears is its own. `LEONIDA_NATIVE_DETAIL_TURNS=0`: not counted.
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

/// How much a texture matters, of what the engine has of it: mov rax, [rcx]; mov rcx, rax. Its one caller is the pass.
const WEIGHS: usize = 0x3E4_3210;
const WEIGHS_ENTRY: [u8; 6] = [0x48, 0x8B, 0x01, 0x48, 0x89, 0xC1];

/// Back within so many milliseconds is a change for nothing.
const SOON: u64 = 10_000;
/// The log says it once in so many, and only if something changed.
const SAYS: u64 = 30_000;

static TURNS: LazyLock<Turns> = LazyLock::new(Turns::new);

/// What the engine has of a texture, 16 bytes of which these are of interest.
#[derive(Clone, Copy)]
struct Entry {
    /// For this frame and the last one: the engine takes the larger.
    weights: [u8; 2],
    /// The textures it stands for (the first of them).
    of: u32,
    /// The finest level there is a use for, and the one the last pass left it.
    wants: u8,
    has: u8,
}

impl Entry {
    fn new([first, second]: [u64; 2]) -> Self {
        let [.., a, b] = first.to_le_bytes();
        let [_, _, _, _, _, wants, has, _] = second.to_le_bytes();
        Self { weights: [a, b], of: second as u32 & 0x3_FFFF, wants: wants >> 1 & 7, has: has >> 1 & 7 }
    }

    /// As the engine says it.
    fn weight(&self) -> u8 {
        self.weights[0].max(self.weights[1])
    }
}

/// Which of the engine's entries it is: they lie next to each other, 16 bytes each.
fn place(entry: *const [u64; 2]) -> usize {
    entry as usize / size_of::<[u64; 2]>()
}

/// What became of the textures from pass to pass.
struct Turns {
    /// For each of the engine's entries: whose it is, the level it came to and the one before, what it had a use for then, and when.
    of: Box<[AtomicU64]>,
    began: Instant,
    changes: AtomicU64,
    back: AtomicU64,
    /// Of those, the ones for which nobody had asked: the use for them was the same at both changes.
    idle: AtomicU64,
    said: AtomicU64,
}

/// No level.
const NONE: u8 = 7;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Seen {
    of: u32,
    level: u8,
    before: u8,
    wants: u8,
    /// Milliseconds since the start.
    at: u64,
}

impl Seen {
    fn word(self) -> u64 {
        u64::from(self.level) | u64::from(self.before) << 3 | u64::from(self.wants) << 6 | u64::from(self.of) << 9 | self.at << 27
    }
    fn of_word(word: u64) -> Self {
        let three = |by: u32| (word >> by) as u8 & 7;
        Self { level: three(0), before: three(3), wants: three(6), of: (word >> 9) as u32 & 0x3_FFFF, at: word >> 27 }
    }
}

impl Turns {
    /// (The engine numbers its entries with 16 bits.)
    fn new() -> Self {
        let none = || AtomicU64::new(0);
        Self { of: (0..1 << 16).map(|_| none()).collect(), began: Instant::now(), changes: none(), back: none(), idle: none(), said: none() }
    }

    /// The entry at `place` as a pass finds it: what the last one made of it is there by now. (Two ways lead to a pass, and both hold
    /// the same lock of the engine: one at a time does this.)
    fn saw(&self, place: usize, entry: &Entry, now: impl Fn() -> u64) {
        let level = entry.has.min(entry.wants);
        let word = &self.of[place % self.of.len()];
        let seen = Seen::of_word(word.load(Relaxed));
        let same = seen.of == entry.of;
        if entry.of == 0 || same && seen.level == level {
            return;
        }
        if !same {
            word.store(Seen { of: entry.of, level, before: NONE, wants: entry.wants, at: 0 }.word(), Relaxed);
            return;
        }
        let at = now();
        self.changes.fetch_add(1, Relaxed);
        if seen.before == level && at.saturating_sub(seen.at) < SOON {
            self.back.fetch_add(1, Relaxed);
            self.idle.fetch_add(u64::from(seen.wants == entry.wants), Relaxed);
        }
        word.store(Seen { of: entry.of, level, before: seen.level, wants: entry.wants, at }.word(), Relaxed);
        if at.saturating_sub(self.said.load(Relaxed)) >= SAYS {
            self.said.store(at, Relaxed);
            tracing::info!("the engine: {}", self.line());
        }
    }

    fn line(&self) -> String {
        let [changes, back, idle] = [&self.changes, &self.back, &self.idle].map(|n| n.load(Relaxed));
        let back = format!("{back} of them back to what it was less than 10 s before ({idle} with no other use for it)");
        format!("textures short of room changed their detail {changes} times, {back}")
    }
}

/// In place of the engine's, and with its answer.
///
/// # Safety
/// `entry` is one of the engine's entries.
unsafe extern "system" fn weighs(entry: *const [u64; 2]) -> u64 {
    // SAFETY: by contract.
    let it = Entry::new(unsafe { entry.read_unaligned() });
    let turns = &*TURNS;
    turns.saw(place(entry), &it, || turns.began.elapsed().as_millis() as u64);
    u64::from(it.weight())
}

/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(base: usize) {
    if std::env::var("LEONIDA_NATIVE_DETAIL_TURNS").is_ok_and(|v| v.trim() == "0") {
        return;
    }
    LazyLock::force(&TURNS);
    // SAFETY: by contract; the bytes are compared, and the function says one thing, which ours says too.
    if let Err(why) = unsafe { leonida_native_loader::replace(base + WEIGHS, &WEIGHS_ENTRY, weighs as *const () as usize) } {
        tracing::warn!("the engine: how much a texture matters, at +{WEIGHS:#x}: {why}; how often its detail changes is not counted");
    }
}

#[cfg(test)]
#[path = "detail_turns_tests.rs"]
mod tests;
