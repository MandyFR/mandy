//! Prototype, not for release: what drains the card's pipeline between commands, counted per
//! frame (`LEONIDA_X_COUNTS=1`), and the ceiling test that drops the title's global barriers
//! (`LEONIDA_X_BARRIERS`, [`level`]; the picture may break from 2 on).

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use crate::barriers::Global;

static C: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];
const N: usize = 20;
pub(crate) const DRAWS: usize = 0;
pub(crate) const DRAWS_EI: usize = 1;
pub(crate) const DISPATCHES: usize = 2;
pub(crate) const DISPATCHES_EI: usize = 3;
/// Draw then dispatch in one list (and the reverse), all; with no barrier between the two.
const TO_COMPUTE: usize = 4;
const TO_GRAPHICS: usize = 5;
const TO_COMPUTE_FREE: usize = 6;
const TO_GRAPHICS_FREE: usize = 7;
/// Switches a barrier-free stretch would save with its dispatches together.
const SAVABLE: usize = 8;
/// Barrier calls by who: the title's groups, its 0x420 syncs, ours, legacy.
pub(crate) const B_TITLE: usize = 9;
pub(crate) const B_SYNC: usize = 10;
pub(crate) const B_OURS: usize = 11;
pub(crate) const B_LEGACY: usize = 12;
/// Of the title's calls: holding an ALL>ALL any access entry; an any-access entry of other
/// syncs; other globals only; textures only; with globals made any access by us.
const K_FULL: usize = 13;
const K_ANY: usize = 14;
const K_NAMED: usize = 15;
const K_TEX: usize = 16;
pub(crate) const K_MADE_ANY: usize = 17;
/// Barrier calls that stand between two draws, no dispatch between.
const B_AMID_DRAWS: usize = 18;
/// And between two dispatches.
const B_AMID_DISPATCHES: usize = 19;

static PAIRS: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_X_COUNTS").is_ok_and(|v| v.trim() == "1"))
}
/// `LEONIDA_X_BARRIERS`: 0 as they are; 1 the texture entries without the COPY we add to reads;
/// 2 and without the any-access global entries (COMMON > COMMON) and the 0x420 waits; 3 and
/// without any global entry but those that order indirect arguments.
pub(crate) fn level() -> u8 {
    static LEVEL: OnceLock<u8> = OnceLock::new();
    *LEVEL.get_or_init(|| {
        let level = std::env::var("LEONIDA_X_BARRIERS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0);
        tracing::info!(level, "X barriers: prototype level (LEONIDA_X_BARRIERS)");
        level
    })
}
pub(crate) fn add(c: usize, n: u64) {
    if on() {
        C[c].fetch_add(n, Relaxed);
    }
}

#[derive(Clone, Copy, Default)]
struct Last {
    list: u64,
    /// 0 nothing yet, 1 a draw, 2 a dispatch.
    kind: u8,
    barriers: u32,
    /// Switches since the last barrier.
    switches: u32,
}
thread_local! {
    static LAST: Cell<Last> = const { Cell::new(Last { list: 0, kind: 0, barriers: 0, switches: 0 }) };
}

/// A command on the list numbered `list`.
pub(crate) fn work(list: u64, compute: bool, indirect: bool) {
    if !on() {
        return;
    }
    add(if compute { DISPATCHES } else { DRAWS }, 1);
    if indirect {
        add(if compute { DISPATCHES_EI } else { DRAWS_EI }, 1);
    }
    let kind = 1 + u8::from(compute);
    let mut l = LAST.get();
    if l.list != list {
        add(SAVABLE, u64::from(l.switches.saturating_sub(1)));
        l = Last { list, ..Last::default() };
    } else if l.kind != 0 && l.kind != kind {
        add(if compute { TO_COMPUTE } else { TO_GRAPHICS }, 1);
        if l.barriers == 0 {
            add(if compute { TO_COMPUTE_FREE } else { TO_GRAPHICS_FREE }, 1);
            l.switches += 1;
        }
    } else if l.kind == kind && l.barriers > 0 {
        add(if compute { B_AMID_DISPATCHES } else { B_AMID_DRAWS }, 1);
    }
    l.kind = kind;
    l.barriers = 0;
    LAST.set(l);
}

/// A barrier call on it (`who`: [`B_TITLE`] and so on), with its global entries.
pub(crate) fn barrier(list: u64, who: usize, globals: &[Global], textures: usize) {
    if !on() {
        return;
    }
    add(who, 1);
    if who == B_TITLE {
        let any = |g: &Global| g.access == [0, 0];
        let full = |g: &Global| any(g) && g.sync[0] & 1 != 0 && g.sync[1] & 1 != 0;
        add(
            if globals.iter().any(full) {
                K_FULL
            } else if globals.iter().any(any) {
                K_ANY
            } else if !globals.is_empty() {
                K_NAMED
            } else {
                K_TEX
            },
            1,
        );
        let mut pairs = PAIRS.lock().unwrap_or_else(|e| e.into_inner());
        let mut name: String =
            globals.iter().map(|g| format!("[{:x}>{:x} {:x}>{:x}]", g.sync[0], g.sync[1], g.access[0], g.access[1])).collect();
        if textures > 0 {
            name.push_str(" +tex");
        }
        *pairs.get_or_insert_with(Default::default).entry(name).or_default() += 1;
    }
    let mut l = LAST.get();
    if l.list == list {
        add(SAVABLE, u64::from(l.switches.saturating_sub(1)));
        l.switches = 0;
        l.barriers += 1;
        LAST.set(l);
    }
}

pub(crate) fn line(frames: f64) {
    if !on() {
        return;
    }
    let c: Vec<f64> = C.iter().map(|a| a.swap(0, Relaxed) as f64 / frames).collect();
    let pairs = PAIRS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    let mut pairs: Vec<_> = pairs.into_iter().collect();
    pairs.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let top: Vec<String> = pairs.iter().take(24).map(|(p, n)| format!("{p} {:.1}", *n as f64 / frames)).collect();
    tracing::info!(
        "X drains per frame: draws {:.0} ({:.0} indirect), dispatches {:.0} ({:.0} indirect); draw>dispatch {:.1} ({:.1} with no \
         barrier between), dispatch>draw {:.1} ({:.1} free), switches grouping would save {:.1}; barrier calls: title {:.1} (full \
         {:.1}, any access {:.1}, named {:.1}, textures only {:.1}; made any access by us {:.1}), 0x420 {:.1}, ours {:.1}, legacy {:.1}; \
         standing between two draws {:.1}, between two dispatches {:.1}",
        c[DRAWS], c[DRAWS_EI], c[DISPATCHES], c[DISPATCHES_EI], c[TO_COMPUTE], c[TO_COMPUTE_FREE], c[TO_GRAPHICS], c[TO_GRAPHICS_FREE],
        c[SAVABLE], c[B_TITLE], c[K_FULL], c[K_ANY], c[K_NAMED], c[K_TEX], c[K_MADE_ANY], c[B_SYNC], c[B_OURS], c[B_LEGACY],
        c[B_AMID_DRAWS], c[B_AMID_DISPATCHES],
    );
    tracing::info!("X title barrier calls per frame by entries [sync>sync access>access]: {}", top.join(", "));
}
