//! A placed texture shown from the first of its levels whose bytes are there (`LEONIDA_FILLED_LEVELS`, on; `0` off).
//!
//! The title may write the view of a texture before the memory of its finer levels is committed: a texture's small levels
//! lie first, and their pages come first. What is not there is read as zeros, and until a later event of the title's at
//! that address the texture was drawn with those levels black. Its host copy has the coarser ones all the same: its views
//! start at the first level from which every byte was there at the last read. What was read is drawn, a little blurred.
//!
//! Such a texture is looked at again every [`EVERY`] frames, on the textures' own thread, until it is whole: when more of
//! its levels are there at two looks in a row (the title commits a page, then fills it) they are read and copied, and the
//! slots that show it are made again behind that copy. A texture that was whole at its read, nearly every one, is never
//! looked at and its views are what they were. Nothing here waits for anything.
// Adapted: see docs/credits.md.

use super::*;

/// The first level with all bytes there: no read of the texture went into a copy yet.
pub(crate) const NEVER_READ: u32 = u32::MAX;
/// Its last read found not even the smallest level's bytes all there.
pub(crate) const NONE_THERE: u32 = u32::MAX - 1;

/// How many frames lie between two looks, how many textures one takes, and how long it may take: a look is a few
/// questions to the system for each, and the thread's first work is the textures the title has just placed.
const EVERY: u64 = 8;
const MOST: usize = 256;
const LONGEST: std::time::Duration = std::time::Duration::from_millis(1);

/// The switch.
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on_by_default("LEONIDA_FILLED_LEVELS");
        tracing::info!(on, "textures: views start at the first level whose bytes are there (LEONIDA_FILLED_LEVELS)");
        on
    })
}

/// The title level a texture's views start at that holds levels `held..end`, all of them there from `present` on.
pub(super) fn shown_from(held: u32, present: u32, end: u32) -> u32 {
    if present > held && present < end && on() { present } else { held }
}

/// The textures that lacked levels at their last read, by address: the level all were there from when last looked at.
struct Lacking {
    textures: BTreeMap<u64, u32>,
    /// The last address looked at: the next look goes on behind it.
    at: u64,
}

static LACKING: Mutex<Lacking> = Mutex::new(Lacking { textures: BTreeMap::new(), at: 0 });
/// How many there are, looked at without the lock.
static HOW_MANY: AtomicU64 = AtomicU64::new(0);
/// Reads that found levels lacking, slots made again, and reads made anew by a look.
static COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn lacking() -> std::sync::MutexGuard<'static, Lacking> {
    LACKING.lock().unwrap_or_else(|e| e.into_inner())
}

impl Lacking {
    /// The next `most` textures to look at, by address from behind the last one, round again at the end.
    fn next(&self, most: usize) -> Vec<(u64, u32)> {
        let behind = self.textures.range((std::ops::Bound::Excluded(self.at), std::ops::Bound::Unbounded));
        let before = self.textures.range(..=self.at);
        behind.chain(before).take(most).map(|(&a, &l)| (a, l)).collect()
    }
}

/// The bytes of `late` were read, and before that read its texture was whole from level `before` on: noted or forgotten,
/// and where its views start elsewhere now, the slots that show it are made again at the next drain.
pub(super) fn read(late: &Late, before: u32) {
    if !on() {
        return;
    }
    let (held, end) = (late.shape.held, late.shape.base + late.shape.levels);
    let now = late.hosted.present.load(Relaxed);
    if now != held {
        let many = {
            let mut lacking = lacking();
            lacking.textures.insert(late.address, now);
            lacking.textures.len()
        };
        HOW_MANY.store(many as u64, Relaxed);
        let reads = COUNTS[0].fetch_add(1, Relaxed) + 1;
        if reads.is_power_of_two() {
            tracing::info!(
                reads,
                slots_made_again = COUNTS[1].load(Relaxed),
                read_again = COUNTS[2].load(Relaxed),
                lacking_now = many,
                address = format_args!("{:#x}", late.address),
                held,
                whole_from = i64::from(now as i32),
                "textures: levels lacked their bytes at the read, the views start behind them (LEONIDA_FILLED_LEVELS; \
                 said at powers of two)"
            );
        }
    } else if HOW_MANY.load(Relaxed) > 0 {
        forget(late.address);
    }
    if shown_from(held, before, end) != shown_from(held, now, end) {
        let slots = with_registry(|r| r.by_address.get(&late.address).map(|s| s.iter().map(|&(slot, _)| slot).collect::<Vec<_>>()));
        told(late.address);
        let slots = slots.unwrap_or_default();
        COUNTS[1].fetch_add(slots.len() as u64, Relaxed);
        with_queue(|q| q.remakes.extend(slots));
    }
}

fn forget(address: u64) {
    let mut lacking = lacking();
    lacking.textures.remove(&address);
    HOW_MANY.store(lacking.textures.len() as u64, Relaxed);
}

/// At a submission: has the textures' thread look, where a texture lacks levels and it is time ([`EVERY`]).
#[inline]
pub(super) fn ask() {
    if HOW_MANY.load(Relaxed) == 0 {
        return;
    }
    static LAST: AtomicU64 = AtomicU64::new(0);
    let (frame, last) = (crate::frame::current(), LAST.load(Relaxed));
    if frame >= last.saturating_add(EVERY) && LAST.compare_exchange(last, frame, Relaxed, Relaxed).is_ok() {
        send(Work::Look);
    }
}

/// What a look at a texture last whole from level `seen` on finds, read whole from `present` on, now whole from `now`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
    /// Its levels are as they were read: nothing to do.
    Same,
    /// More of them are there, for the first time (or again more): to be read at the next look.
    More,
    /// They were there at the last look too: read them.
    Read,
}

fn found(present: u32, seen: u32, now: u32) -> Found {
    if now >= present {
        Found::Same
    } else if now < seen {
        Found::More
    } else {
        Found::Read
    }
}

/// Looks at textures that lack levels, on the textures' thread.
pub(super) fn look() {
    let began = std::time::Instant::now();
    let next = lacking().next(MOST);
    for (n, (address, seen)) in next.into_iter().enumerate() {
        if n > 0 && began.elapsed() >= LONGEST {
            break;
        }
        lacking().at = address;
        let entry = with_registry(|r| r.entries.get(&address).map(|e| (e.shape.clone(), e.hosted.clone())));
        // (Released, or whole at a read since.)
        let Some((shape, hosted)) = entry else {
            forget(address);
            continue;
        };
        let present = hosted.present.load(Relaxed);
        if present == shape.held {
            forget(address);
            continue;
        }
        // (A read of it is under way.)
        if present == NEVER_READ || hosted.queued.load(Relaxed) > 0 {
            continue;
        }
        let now = complete_from(address, &shape);
        match found(present, seen, now) {
            Found::Same => {}
            Found::More => {
                if let Some(level) = lacking().textures.get_mut(&address) {
                    *level = now;
                }
            }
            Found::Read => read_again(address, &shape, &hosted),
        }
    }
}

/// Queues another read of the texture at `address`, unless the title has placed another there or released it.
fn read_again(address: u64, shape: &Arc<Shape>, hosted: &Arc<Hosted>) {
    let _one = EVENT.lock().unwrap_or_else(|e| e.into_inner());
    with_registry(|r| {
        if !r.entries.get(&address).is_some_and(|e| Arc::ptr_eq(&e.hosted, hosted)) {
            return;
        }
        COUNTS[2].fetch_add(1, Relaxed);
        // Under the registry's lock: the queue's order is the registry's.
        hosted.queued.fetch_add(1, Relaxed);
        let late = Late::new(hosted.clone(), shape.clone(), address);
        with_queue(|q| q.uploads.push(Pending { late: late.clone(), frame: crate::frame::current() }));
        send_late(&late);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_start_behind_the_levels_that_lack_bytes() {
        if !on() {
            return;
        }
        // Whole, never read, or with nothing there: as the title says.
        for present in [0, NEVER_READ, NONE_THERE, 9, 10] {
            assert_eq!(shown_from(0, present, 9), 0, "{present}");
        }
        assert_eq!(shown_from(0, 3, 9), 3);
        assert_eq!(shown_from(2, 3, 9), 3);
        assert_eq!(shown_from(2, 1, 9), 2, "a level the host texture has not");
        assert_eq!(shown_from(0, 8, 9), 8, "the smallest alone");
    }

    #[test]
    fn levels_are_read_when_two_looks_in_a_row_find_them() {
        assert_eq!(found(4, 4, 4), Found::Same);
        assert_eq!(found(4, 4, 1), Found::More, "the first look that finds them");
        assert_eq!(found(4, 1, 1), Found::Read, "the second");
        assert_eq!(found(4, 1, 0), Found::More, "more came meanwhile: one look more");
        assert_eq!(found(4, 0, 2), Found::Read, "fewer than at the last look, more than were read");
        assert_eq!(found(NONE_THERE, NONE_THERE, 5), Found::More);
        assert_eq!(found(NONE_THERE, NONE_THERE, NONE_THERE), Found::Same);
        assert_eq!(found(4, 1, NONE_THERE), Found::Same, "gone again");
    }

    #[test]
    fn looks_go_round_every_texture() {
        let mut lacking = Lacking { textures: (1..=5).map(|a| (a * 0x1000, 2)).collect(), at: 0 };
        let mut seen = Vec::new();
        for _ in 0..5 {
            let next = lacking.next(2);
            assert_eq!(next.len(), 2);
            lacking.at = next[1].0;
            seen.extend(next.iter().map(|n| n.0 >> 12));
        }
        assert_eq!(seen, [1, 2, 3, 4, 5, 1, 2, 3, 4, 5]);
        assert_eq!(lacking.next(100).len(), 5, "each once");
        lacking.textures.clear();
        assert!(lacking.next(2).is_empty());
    }

    /// A view's levels, moved to those that are there: what the host view names of the host texture.
    #[test]
    fn a_views_levels_start_at_the_first_that_is_there() {
        // A 2D view (dimension 4) of levels 0 to the last, of a texture of 9 levels.
        let mut words = [0u32; 10];
        (words[1], words[4], words[5]) = (4, 0, 9);
        assert!(from_level(&mut words, 0, 3, 9));
        assert_eq!((words[4], words[5]), (3, 6));
        // Of levels 5 and 6, there already: as it was.
        (words[4], words[5]) = (5, 2);
        assert!(from_level(&mut words, 0, 3, 9));
        assert_eq!((words[4], words[5]), (5, 2));
        // Of levels 0 and 1, both lacking: the first that is there.
        (words[4], words[5]) = (0, 2);
        assert!(from_level(&mut words, 0, 3, 9));
        assert_eq!((words[4], words[5]), (3, 1));
    }
}
