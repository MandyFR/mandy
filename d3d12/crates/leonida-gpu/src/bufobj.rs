//! Buffer objects the CPU writes only under a write lock, final between two unlocks (`LEONIDA_BUFOBJ_FINALS=1`, off
//! by default).
//!
//! The loader hears the title's buffer object events (`leonida_loader::bufobj`): creations, write locks opened,
//! locks closed, memory released. A buffer object is in the class when its creation allocated its memory from the
//! write-combined heap (memory flags: bit 2 set, CPU kind 0 or 1), it is not a texture, it has no bind the GPU writes
//! through (unordered access 0x80, copy destination 0x104 or 0x108) and no readback mark. Its bytes change only
//! inside a write lock or by the initial data its creation copies in. So:
//! - a creation with initial data makes the object final ([`crate::finals`]), one without ends what was final there;
//! - a write lock opened over it ends what is final in the locked range, before the title writes there;
//! - the last unlock of the write locks open over a range makes that range final again, with a new generation;
//! - a release ends what is final in the object and forgets it.
//!
//! A host copy then takes the object's bytes once per generation through its usual refresh and passes over them
//! afterwards without asking the write watch ([`crate::finals::plan`]). A write of ours there ends the range
//! ([`crate::finals::written`]); a copy that shaders write is never planned with final ranges.
//!
//! What it assumes: no CPU write reaches such an object outside a write lock. `LEONIDA_STREAMED_FINALS_CHECK=1`
//! (diagnostics) checks it for every final range, these included: a changed checksum is counted and said.
//!
//! Buffers the GPU writes (the "taken" class) are only counted here: their creations are seen and left out.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::finals::Ended;

/// `LEONIDA_BUFOBJ_FINALS=1` (read by the loader, which places the hooks).
pub const BUFOBJ_FINALS_ENV: &str = "LEONIDA_BUFOBJ_FINALS";

/// A buffer object as the title holds it (the loader's reading).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Buffer {
    pub memory: usize,
    pub len: usize,
    pub bind: u16,
    pub mem_flags: u16,
}

/// A lock as the title holds it (the loader's reading).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lock {
    pub ptr: usize,
    pub size: usize,
    /// 1 read, 2 write, 3 read-write, 4 discard, 5 no-overwrite.
    pub mode: u8,
    pub buffer: Option<Buffer>,
}

/// Why a buffer object is not in the class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Out {
    Texture = 0,
    /// Memory the creation did not allocate from the write-combined heap.
    Elsewhere = 1,
    /// A bind the GPU writes through: the "taken" class, not handled yet.
    GpuWrites = 2,
    Readback = 3,
    Empty = 4,
}
const OUTS: usize = 5;

/// Whether `b` is in the class, or why not.
fn class(b: &Buffer) -> Result<(), Out> {
    if b.mem_flags & 0x1F80 == 0x980 {
        return Err(Out::Texture);
    }
    if b.mem_flags & 4 == 0 || b.mem_flags & 3 > 1 {
        return Err(Out::Elsewhere);
    }
    if b.bind & 0x80 != 0 || b.bind & 0x104 == 0x104 || b.bind & 0x108 == 0x108 {
        return Err(Out::GpuWrites);
    }
    if (b.mem_flags >> 3) & 2 != 0 {
        return Err(Out::Readback);
    }
    if b.len == 0 || b.memory == 0 {
        return Err(Out::Empty);
    }
    Ok(())
}

/// Whether a lock of `mode` may write.
fn writes(mode: u8) -> bool {
    mode != 1
}

/// An object of the class: its bytes, and the write locks open over it per locked range (start -> (end, openers)).
#[derive(Debug, Default)]
struct Object {
    len: usize,
    open: BTreeMap<usize, (usize, u32)>,
}

/// What an event asks of the final ranges.
#[derive(Debug, PartialEq, Eq)]
enum Do {
    Nothing,
    Make(usize, usize),
    End(usize, usize, Ended),
}

/// The class's objects by memory, and the decisions on the title's events (no final range is touched here: the
/// caller does what is returned, so the rules are tested without the registry of final ranges).
#[derive(Debug, Default)]
struct Objects(BTreeMap<usize, Object>);

impl Objects {
    /// The object holding `at`: its memory.
    fn holding(&self, at: usize) -> Option<usize> {
        let (&memory, o) = self.0.range(..=at).next_back()?;
        (at < memory + o.len).then_some(memory)
    }

    /// What a creation does, and whether the object is in the class.
    fn created(&mut self, b: &Buffer, data: bool) -> (Do, Result<(), Out>) {
        // Memory handed out again: whatever was there is gone.
        let before = self.0.remove(&b.memory).map_or(0, |o| o.len);
        if let Err(why) = class(b) {
            let what = if before > 0 { Do::End(b.memory, b.memory + before, Ended::Released) } else { Do::Nothing };
            return (what, Err(why));
        }
        self.0.insert(b.memory, Object { len: b.len, open: BTreeMap::new() });
        let what = if data {
            Do::Make(b.memory, b.memory + b.len)
        } else {
            Do::End(b.memory, b.memory + b.len.max(before), Ended::Released)
        };
        (what, Ok(()))
    }

    /// The part of `l`'s range inside its object, and the object's memory.
    fn locked_part(&self, l: &Lock) -> Option<(usize, usize, usize)> {
        let memory = self.holding(l.ptr)?;
        let end = memory + self.0[&memory].len;
        let to = l.ptr.saturating_add(l.size.max(1)).min(end);
        (l.ptr < to).then_some((memory, l.ptr, to))
    }

    fn locked(&mut self, l: &Lock) -> Do {
        if !writes(l.mode) {
            return Do::Nothing;
        }
        let Some((memory, from, to)) = self.locked_part(l) else {
            return Do::Nothing;
        };
        let o = self.0.get_mut(&memory).expect("held");
        let e = o.open.entry(from).or_insert((to, 0));
        e.0 = e.0.max(to);
        e.1 += 1;
        Do::End(from, to, Ended::Opened)
    }

    fn unlocking(&mut self, l: &Lock) -> Do {
        if !writes(l.mode) {
            return Do::Nothing;
        }
        let Some((memory, from, _)) = self.locked_part(l) else {
            return Do::Nothing;
        };
        let o = self.0.get_mut(&memory).expect("held");
        // A lock not seen open (nothing to close): its range was never ended by an open of ours, so nothing is
        // made final either.
        let Some(&(to, openers)) = o.open.get(&from) else {
            return Do::Nothing;
        };
        if openers > 1 {
            o.open.insert(from, (to, openers - 1));
            return Do::Nothing;
        }
        o.open.remove(&from);
        // Another write lock still open over part of it: not final yet.
        if o.open.iter().any(|(&a, &(e, _))| a < to && e > from) {
            return Do::Nothing;
        }
        Do::Make(from, to)
    }

    fn released(&mut self, memory: usize) -> Do {
        match self.0.remove(&memory) {
            Some(o) => Do::End(memory, memory + o.len, Ended::Released),
            None => Do::Nothing,
        }
    }
}

static OBJECTS: Mutex<Objects> = Mutex::new(Objects(BTreeMap::new()));

fn objects() -> std::sync::MutexGuard<'static, Objects> {
    OBJECTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Per frame line: creations in the class, out by reason, ranges made final, ends by an open lock, releases.
static IN: AtomicU64 = AtomicU64::new(0);
static OUT: [AtomicU64; OUTS] = [const { AtomicU64::new(0) }; OUTS];
static MADE: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static OPENED: AtomicU64 = AtomicU64::new(0);
static RELEASED: AtomicU64 = AtomicU64::new(0);

fn apply(what: Do) {
    match what {
        Do::Nothing => {}
        Do::Make(a, b) => {
            crate::finals::make(a, b, a);
            MADE[0].fetch_add(1, Relaxed);
            MADE[1].fetch_add((b - a) as u64, Relaxed);
        }
        Do::End(a, b, why) => {
            match why {
                Ended::Opened => OPENED.fetch_add(1, Relaxed),
                _ => RELEASED.fetch_add(1, Relaxed),
            };
            crate::finals::end(a, b, why);
        }
    }
}

/// The loader's events, on the title's threads (the decision under the lock, the final ranges after it).
pub fn created(b: Buffer, data: bool) {
    let (what, class) = objects().created(&b, data);
    match class {
        Ok(()) => IN.fetch_add(1, Relaxed),
        Err(why) => OUT[why as usize].fetch_add(1, Relaxed),
    };
    apply(what);
}

pub fn locked(l: Lock) {
    let what = objects().locked(&l);
    apply(what);
}

pub fn unlocking(l: Lock) {
    let what = objects().unlocking(&l);
    apply(what);
}

pub fn released(memory: usize, _cpu_kind: u8) {
    let what = objects().released(memory);
    apply(what);
}

/// With the frame line: per frame, what the events did.
pub(crate) fn line(frames: f64) {
    let made = MADE[0].swap(0, Relaxed);
    let created = IN.swap(0, Relaxed);
    let out = OUT.each_ref().map(|c| c.swap(0, Relaxed));
    if made + created + out.iter().sum::<u64>() == 0 {
        return;
    }
    let f = frames.max(1.0);
    let (alive, bytes) = {
        let o = objects();
        (o.0.len(), o.0.values().map(|o| o.len as u64).sum::<u64>())
    };
    tracing::info!(
        "buffer object finals ({BUFOBJ_FINALS_ENV}), per frame: {:.1} creations in the class, out: {:.1} textures, \
         {:.1} elsewhere, {:.1} GPU-written, {:.1} readback, {:.1} empty; {:.1} ranges made final ({:.3} MB), \
         {:.1} ended by a write lock, {:.1} by a release or a creation; {alive} objects alive ({:.1} MB)",
        created as f64 / f,
        out[0] as f64 / f,
        out[1] as f64 / f,
        out[2] as f64 / f,
        out[3] as f64 / f,
        out[4] as f64 / f,
        made as f64 / f,
        MADE[1].swap(0, Relaxed) as f64 / 1e6 / f,
        OPENED.swap(0, Relaxed) as f64 / f,
        RELEASED.swap(0, Relaxed) as f64 / f,
        bytes as f64 / 1e6,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A buffer of the class: memory the creation allocated (bit 2), CPU kind 1, a plain bind.
    fn buffer(memory: usize, len: usize) -> Buffer {
        Buffer { memory, len, bind: 0x8, mem_flags: 0x5 }
    }

    fn lock(ptr: usize, size: usize, mode: u8) -> Lock {
        Lock { ptr, size, mode, buffer: None }
    }

    #[test]
    fn the_class_leaves_out_textures_gpu_writes_readback_and_other_memory() {
        assert_eq!(class(&buffer(0x1000, 64)), Ok(()));
        assert_eq!(class(&Buffer { mem_flags: 0x980 | 5, ..buffer(0x1000, 64) }), Err(Out::Texture));
        assert_eq!(class(&Buffer { mem_flags: 0x1, ..buffer(0x1000, 64) }), Err(Out::Elsewhere));
        assert_eq!(class(&Buffer { mem_flags: 0x6, ..buffer(0x1000, 64) }), Err(Out::Elsewhere));
        for bind in [0x80, 0x88, 0x104, 0x108] {
            assert_eq!(class(&Buffer { bind, ..buffer(0x1000, 64) }), Err(Out::GpuWrites), "{bind:#x}");
        }
        assert_eq!(class(&Buffer { mem_flags: 0x5 | 0x10, ..buffer(0x1000, 64) }), Err(Out::Readback));
        assert_eq!(class(&buffer(0x1000, 0)), Err(Out::Empty));
    }

    #[test]
    fn a_creation_with_data_is_final_and_one_without_is_not() {
        let mut o = Objects::default();
        assert_eq!(o.created(&buffer(0x1000, 0x100), true), (Do::Make(0x1000, 0x1100), Ok(())));
        assert_eq!(o.created(&buffer(0x2000, 0x100), false), (Do::End(0x2000, 0x2100, Ended::Released), Ok(())));
        assert_eq!(
            o.created(&Buffer { bind: 0x80, ..buffer(0x3000, 0x100) }, true),
            (Do::Nothing, Err(Out::GpuWrites))
        );
        assert_eq!(o.holding(0x10ff), Some(0x1000));
        assert_eq!(o.holding(0x1100), None);
        assert_eq!(o.holding(0x3000), None);
    }

    #[test]
    fn a_write_lock_ends_its_range_and_its_unlock_makes_it_final_again() {
        let mut o = Objects::default();
        let _ = o.created(&buffer(0x1000, 0x100), true);
        assert_eq!(o.locked(&lock(0x1040, 0x20, 2)), Do::End(0x1040, 0x1060, Ended::Opened));
        assert_eq!(o.unlocking(&lock(0x1040, 0x20, 2)), Do::Make(0x1040, 0x1060));
        // Cut at the object's end.
        assert_eq!(o.locked(&lock(0x10f0, 0x100, 4)), Do::End(0x10f0, 0x1100, Ended::Opened));
        assert_eq!(o.unlocking(&lock(0x10f0, 0x100, 4)), Do::Make(0x10f0, 0x1100));
    }

    #[test]
    fn read_locks_and_locks_outside_the_class_do_nothing() {
        let mut o = Objects::default();
        let _ = o.created(&buffer(0x1000, 0x100), true);
        assert_eq!(o.locked(&lock(0x1000, 0x100, 1)), Do::Nothing);
        assert_eq!(o.unlocking(&lock(0x1000, 0x100, 1)), Do::Nothing);
        assert_eq!(o.locked(&lock(0x5000, 0x100, 2)), Do::Nothing);
    }

    #[test]
    fn an_unlock_not_seen_open_makes_nothing_final() {
        let mut o = Objects::default();
        let _ = o.created(&buffer(0x1000, 0x100), false);
        assert_eq!(o.unlocking(&lock(0x1000, 0x100, 2)), Do::Nothing);
    }

    #[test]
    fn nested_and_overlapping_locks_make_it_final_only_at_the_last_close() {
        let mut o = Objects::default();
        let _ = o.created(&buffer(0x1000, 0x100), true);
        o.locked(&lock(0x1000, 0x100, 2));
        o.locked(&lock(0x1000, 0x100, 2));
        assert_eq!(o.unlocking(&lock(0x1000, 0x100, 2)), Do::Nothing);
        o.locked(&lock(0x1080, 0x10, 2));
        assert_eq!(o.unlocking(&lock(0x1000, 0x100, 2)), Do::Nothing, "another lock is still open inside");
        assert_eq!(o.unlocking(&lock(0x1080, 0x10, 2)), Do::Make(0x1080, 0x1090));
    }

    #[test]
    fn a_release_ends_the_object_and_forgets_it() {
        let mut o = Objects::default();
        let _ = o.created(&buffer(0x1000, 0x100), true);
        assert_eq!(o.released(0x1000), Do::End(0x1000, 0x1100, Ended::Released));
        assert_eq!(o.released(0x1000), Do::Nothing);
        assert_eq!(o.locked(&lock(0x1000, 0x10, 2)), Do::Nothing);
    }

    #[test]
    fn memory_made_again_outside_the_class_ends_the_old_object() {
        let mut o = Objects::default();
        let _ = o.created(&buffer(0x1000, 0x100), true);
        assert_eq!(
            o.created(&Buffer { bind: 0x80, ..buffer(0x1000, 0x80) }, true),
            (Do::End(0x1000, 0x1100, Ended::Released), Err(Out::GpuWrites))
        );
        assert_eq!(o.holding(0x1000), None);
    }
}
