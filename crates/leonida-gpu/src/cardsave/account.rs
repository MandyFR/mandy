//! Once a minute, at the default level: where the card's memory is
//! (`LEONIDA_CARD_ACCOUNT`, on by default).
//!
//! `crate::hostmem` writes its account only while the card's use is over the
//! system's budget, and `crate::unnamed` says what no pool names. A report from
//! an 8 GB card that stands just under its budget said neither what its targets
//! take nor what is held for nothing. This line has the use and the budget, then
//! each part once: the targets (the shared alias pool, and those with memory of
//! their own), the depth textures' twins, the streamed textures and what their
//! heaps hold unused, geometry, ray tracing, the upscaler, the copies of title
//! memory, the rest; and the texture objects that take the most, by shape. Two
//! runs then compare part by part.
//!
//! Of the depth textures' twins it says how many the title ever took into use, and
//! how many in the last minute, and what making them in play took
//! (`crate::resource::latetwin`).
//!
//! It reads counts kept anyway, and the texture objects by shape under their own
//! lock, once a minute.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::hostmem::{Account, Place, Pool, Shape, Use};

const EVERY: Duration = Duration::from_secs(60);
/// The shapes of texture objects said.
const SHAPES: usize = 8;

fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_CARD_ACCOUNT"))
}

/// The bytes of a kind of object that were ever used, of those alive, and those
/// used since the last look.
pub(crate) struct Taken {
    ever: AtomicU64,
    lately: AtomicU64,
    /// The look to come, from 1: what an object used is marked with.
    look: AtomicU32,
}

/// The depth textures' twins, used where the title takes the texture into
/// unordered access.
pub(crate) static TWINS: Taken = Taken::new();

impl Taken {
    const fn new() -> Self {
        Self { ever: AtomicU64::new(0), lately: AtomicU64::new(0), look: AtomicU32::new(1) }
    }

    /// The object of `mark` (0 when it is made), of `bytes`, is used.
    pub(crate) fn used(&self, mark: &AtomicU32, bytes: impl Fn() -> u64) {
        let now = self.look.load(Relaxed);
        if mark.load(Relaxed) == now {
            return;
        }
        let before = mark.swap(now, Relaxed);
        if before == 0 {
            self.ever.fetch_add(bytes(), Relaxed);
        }
        if before != now {
            self.lately.fetch_add(bytes(), Relaxed);
        }
    }

    /// It is let go.
    pub(crate) fn gone(&self, mark: &AtomicU32, bytes: impl Fn() -> u64) {
        if mark.load(Relaxed) != 0 {
            self.ever.fetch_sub(bytes(), Relaxed);
        }
    }

    /// The bytes used since they were made, and since the last look.
    fn look(&self) -> [u64; 2] {
        self.look.fetch_add(1, Relaxed);
        [self.ever.load(Relaxed), self.lately.swap(0, Relaxed)]
    }
}

/// Once a second (`crate::hostmem::second`): the line, where a minute went by
/// since the last or since the first look.
pub(crate) fn second() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    if !wanted() || !due(&mut LAST.lock().unwrap_or_else(|e| e.into_inner()), Instant::now()) {
        return;
    }
    let Some(figures) = crate::cardmem::figures() else { return };
    let seen = Seen {
        used: figures.used,
        budget: figures.system,
        target: figures.target(),
        account: crate::hostmem::now(),
        kept: crate::mips::kept_bytes(),
        texture_heaps: crate::texheap::blocks().map_or(0, |[heaps, ..]| heaps),
        title_pages: crate::poolheap::title_pages(),
        upscaler: crate::dlss::card_bytes(),
        shapes: crate::hostmem::shapes(),
        twins: TWINS.look(),
        late: crate::resource::latetwin::made(),
        heaps: crate::heaps::card_heaps().map(|[_, bytes, taken]| bytes.saturating_sub(taken)),
        heaps_made: crate::heaps::made_lately(),
        pieces: crate::pieces::alive(),
        traced: {
            let ([positions, structures], ([leased, buffers, _], _)) = (crate::sparse::ray_tracing_held(), crate::rt::prebuilt_memory());
            [positions, structures, leased, buffers]
        },
    };
    tracing::info!("{}", crate::hostmem::continued(&text(&seen)));
}

/// Whether [`EVERY`] went by since `last`, which then is `now`; the first look
/// only starts the minute.
fn due(last: &mut Option<Instant>, now: Instant) -> bool {
    match *last {
        Some(at) if now.duration_since(at) < EVERY => false,
        before => {
            *last = Some(now);
            before.is_some()
        }
    }
}

/// What the line is made of, in bytes.
struct Seen {
    used: u64,
    budget: u64,
    target: u64,
    account: Account,
    /// Of the streamed textures, those no handle shows.
    kept: u64,
    texture_heaps: u64,
    /// The title's own pages under the alias pool's members.
    title_pages: u64,
    /// By NGX's count, where it gives one.
    upscaler: Option<u64>,
    shapes: Vec<(Shape, [u64; 2])>,
    /// Of the twins, those used since they were made and since the last line.
    twins: [u64; 2],
    /// `crate::resource::latetwin::made`.
    late: [u64; 3],
    /// The free space of `crate::heaps`' card heaps: any buffer's, ray tracing's (geometry's
    /// too with `LEONIDA_CARD_HEAPS_SNUG`), geometry's, ray tracing's small ones.
    heaps: [u64; 4],
    /// `crate::heaps::made_lately`.
    heaps_made: [u64; 3],
    /// The bytes of streamed geometry's pieces, in their chunks.
    pieces: u64,
    /// Ray tracing's chunks of positions and of the title's structures; its prebuilt
    /// structures and the buffers they share.
    traced: [u64; 4],
}

fn mb(bytes: u64) -> u64 {
    bytes >> 20
}

fn text(seen: &Seen) -> String {
    let card = |pool: Pool| seen.account.pools[pool as usize][Place::Card as usize];
    let of = |what: Use| seen.shapes.iter().filter(|(s, _)| s.what == what).map(|(_, [_, bytes])| bytes).sum::<u64>();
    let (targets, twins, pictures) = (of(Use::Target), of(Use::Twin), of(Use::Picture));
    let pool = card(Pool::AliasPool);
    let shared = if pool == 0 {
        String::new()
    } else {
        format!("{} in the shared pool for {} of the title's pages, ", mb(pool), mb(seen.title_pages))
    };
    let free = seen.account.free[Place::Card as usize].saturating_sub(seen.account.streamed_free);
    let [any, buffers, geometry, small] = seen.heaps;
    let others = [Pool::FrameGen, Pool::Sharpen, Pool::Upload, Pool::ReadBack, Pool::Diagnostics].map(card);
    let parts = [
        format!(
            "where the card's memory is, MB (LEONIDA_CARD_ACCOUNT): in use {} of the system's {}, the layer aims at {}",
            mb(seen.used),
            mb(seen.budget),
            mb(seen.target)
        ),
        format!("targets {}: {shared}{} on their own", mb(pool + targets), mb(targets)),
        format!(
            "depth textures' twins {} ({} of it ever used, {} since the last line, {} made at their first use in {:.1} ms, \
             the longest {:.1}), buffers to copy through {}",
            mb(twins),
            mb(seen.twins[0]),
            mb(seen.twins[1]),
            seen.late[0],
            seen.late[1] as f64 / 1e3,
            seen.late[2] as f64 / 1e3,
            mb(card(Pool::Textures).saturating_sub(targets + twins + pictures))
        ),
        format!(
            "textures {}: {} streamed ({} of it shown by nothing), {} unused in their {} heaps, {} made as objects",
            mb(card(Pool::Streamed) + seen.account.streamed_free + pictures),
            mb(card(Pool::Streamed)),
            mb(seen.kept),
            mb(seen.account.streamed_free),
            seen.texture_heaps,
            mb(pictures)
        ),
        format!(
            "geometry {} (its pieces {}), ray tracing {} (positions {}, structures {}, prebuilt ones {} in buffers of {})",
            mb(card(Pool::Geometry)),
            mb(seen.pieces),
            mb(card(Pool::RayTracing)),
            mb(seen.traced[0]),
            mb(seen.traced[1]),
            mb(seen.traced[2]),
            mb(seen.traced[3])
        ),
        format!(
            "copies of title memory {}, the title's graphics heap {}, tables and lists' scratch {}, unused in the buffers' \
             heaps {} ({} geometry's, {} ray tracing's, {} the copies', {} any buffer's), {} of them made since the \
             last line in {:.1} ms, the longest {:.1}",
            mb(card(Pool::Copies)),
            mb(card(Pool::FedHeap)),
            mb(card(Pool::Bind)),
            mb(free),
            mb(geometry),
            mb(buffers + small),
            mb(free.saturating_sub(seen.heaps.iter().sum())),
            mb(any),
            seen.heaps_made[0],
            seen.heaps_made[1] as f64 / 1e3,
            seen.heaps_made[2] as f64 / 1e3
        ),
        format!("frame generation, sharpening, transfers and timing {}", mb(others.iter().sum())),
        format!(
            "in no pool {}{} (the driver, pipelines, the swap chain, the upscaler)",
            mb(seen.used.saturating_sub(seen.account.total(Place::Card))),
            seen.upscaler.map_or(String::new(), |bytes| format!(", {} of it the upscaler's", mb(bytes)))
        ),
        format!(
            "the largest texture objects outside the pools: {}",
            seen.shapes.iter().take(SHAPES).map(|(shape, counts)| shape_text(shape, *counts)).collect::<Vec<_>>().join(", ")
        ),
    ];
    parts.join("; ")
}

/// `3 targets 1707x960 f41 26`: how many, their size and format, their MB.
fn shape_text(shape: &Shape, [n, bytes]: [u64; 2]) -> String {
    let what = match shape.what {
        Use::Target => "target",
        Use::Twin => "twin",
        Use::Picture => "picture",
    };
    let mut size = format!("{}x{}", shape.width, shape.height);
    if shape.layers > 1 {
        size.push_str(&format!("x{}", shape.layers));
    }
    if shape.mips > 1 {
        size.push_str(&format!(" {} mips", shape.mips));
    }
    if shape.samples > 1 {
        size.push_str(&format!(" {} samples", shape.samples));
    }
    format!("{n} {what}{} {size} f{} {}", if n == 1 { "" } else { "s" }, shape.format, mb(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn shape(what: Use, width: u64, height: u32, format: i32) -> Shape {
        Shape { what, width, height, layers: 1, mips: 1, samples: 1, format }
    }

    /// Of the shape of a drive on an 8 GB card at 1440p.
    fn a_drive() -> Seen {
        let mut account = Account { pools: [[0; 2]; 13], free: [226 * MB, 0], streamed_free: 151 * MB };
        for (pool, bytes) in [
            (Pool::Textures, 1_265),
            (Pool::Geometry, 1_160),
            (Pool::Streamed, 1_128),
            (Pool::AliasPool, 939),
            (Pool::Copies, 863),
            (Pool::RayTracing, 350),
            (Pool::FedHeap, 174),
            (Pool::Bind, 113),
            (Pool::Sharpen, 14),
        ] {
            account.pools[pool as usize][Place::Card as usize] = bytes * MB;
        }
        Seen {
            used: 7_110 * MB,
            budget: 7_099 * MB,
            target: 6_175 * MB,
            account,
            kept: 4 * MB,
            texture_heaps: 40,
            title_pages: 397 * MB,
            upscaler: Some(148 * MB),
            shapes: vec![
                (Shape { layers: 6, mips: 3, ..shape(Use::Target, 2_048, 2_048, 40) }, [1, 600 * MB]),
                (shape(Use::Picture, 4_096, 4_096, 98), [12, 400 * MB]),
                (shape(Use::Twin, 1_707, 960, 39), [2, 200 * MB]),
            ],
            twins: [30 * MB, 9 * MB],
            late: [3, 1_260, 700],
            heaps: [5 * MB, 17 * MB, 40 * MB, 3 * MB],
            heaps_made: [12, 3_400, 900],
            pieces: 1_010 * MB,
            traced: [90, 120, 60, 100].map(|mb| mb * MB),
        }
    }

    /// The numbers a part starts with, for its sum.
    fn number(part: &str) -> u64 {
        part.split(|c: char| !c.is_ascii_digit()).find(|w| !w.is_empty()).expect("a number").parse().expect("a number")
    }

    #[test]
    fn every_part_of_the_card_is_said_once_and_they_make_up_the_use() {
        let said = text(&a_drive());
        let parts: Vec<&str> = said.split("; ").collect();
        assert_eq!(parts[0], "where the card's memory is, MB (LEONIDA_CARD_ACCOUNT): in use 7110 of the system's 7099, the layer aims at 6175");
        assert_eq!(parts[1], "targets 1539: 939 in the shared pool for 397 of the title's pages, 600 on their own");
        assert_eq!(parts[2], "depth textures' twins 200 (30 of it ever used, 9 since the last line, 3 made at their first use in 1.3 ms, the longest 0.7), buffers to copy through 65");
        assert_eq!(parts[3], "textures 1679: 1128 streamed (4 of it shown by nothing), 151 unused in their 40 heaps, 400 made as objects");
        assert_eq!(parts[4], "geometry 1160 (its pieces 1010), ray tracing 350 (positions 90, structures 120, prebuilt ones 60 in buffers of 100)");
        assert!(parts[5].ends_with("unused in the buffers' heaps 75 (40 geometry's, 20 ray tracing's, 10 the copies', 5 any buffer's), 12 of them made since the last line in 3.4 ms, the longest 0.9"), "{said}");
        assert_eq!(parts[7], "in no pool 878, 148 of it the upscaler's (the driver, pipelines, the swap chain, the upscaler)");
        assert_eq!(parts[8], "the largest texture objects outside the pools: 1 target 2048x2048x6 3 mips f40 600, 12 pictures 4096x4096 f98 400, 2 twins 1707x960 f39 200");
        // Every MB of the use is in one part.
        let sum: u64 = [1, 3, 6, 7].map(|i| number(parts[i])).iter().sum::<u64>()
            + [number(parts[2]), 65].iter().sum::<u64>()
            + [1_160, 350].iter().sum::<u64>()
            + parts[5].split(", ").take(4).map(number).sum::<u64>();
        assert_eq!(sum, 7_110);
        assert!(crate::hostmem::continued(&said).lines().all(|line| line.len() <= 200), "{said}");
    }

    #[test]
    fn without_a_shared_pool_or_a_count_from_the_upscaler_neither_is_said() {
        let mut seen = a_drive();
        seen.account.pools[Pool::AliasPool as usize][Place::Card as usize] = 0;
        seen.upscaler = None;
        let said = text(&seen);
        assert!(said.contains("; targets 600: 600 on their own;"), "{said}");
        assert!(said.contains("in no pool 1817 (the driver"), "{said}");
    }

    #[test]
    fn what_was_ever_used_and_what_lately_are_counted_once_each() {
        let taken = Taken::new();
        let [a, b, c] = [0; 3].map(AtomicU32::new);
        taken.used(&a, || 5);
        taken.used(&a, || 5);
        taken.used(&b, || 7);
        assert_eq!(taken.look(), [12, 12]);
        assert_eq!(taken.look(), [12, 0]);
        taken.used(&a, || 5);
        assert_eq!(taken.look(), [12, 5]);
        // One let go is not alive any more; one never used never counted.
        taken.gone(&b, || 7);
        taken.gone(&c, || 100);
        assert_eq!(taken.look(), [5, 0]);
    }

    #[test]
    fn the_line_comes_a_minute_after_the_first_look_and_every_minute_from_there() {
        let (mut last, start) = (None, Instant::now());
        let said: Vec<u64> = (0..=200).filter(|&s| due(&mut last, start + Duration::from_secs(s))).collect();
        assert_eq!(said, [60, 120, 180]);
    }
}
