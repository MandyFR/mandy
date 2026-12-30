//! A depth texture's colour twin, made when shaders first write the texture
//! (`LEONIDA_TWIN_LATE`, on by default).
//!
//! The host gives a depth texture no unordered access, so what shaders write of
//! one goes to a colour texture beside it ([`Twin`]). The title allows unordered
//! access on many more depth textures than it writes so, all its shadow maps among
//! them, and each had its twin from the start: 294 MB on an 8 GB card, of which a
//! twin holds something only from the title's barrier into unordered access to the
//! one out of it.
//!
//! Now the texture is made alone, and its twin at the first of these, whichever
//! thread comes to it:
//! - a barrier of the title's into unordered access or out of it. Lists are
//!   recorded side by side, so the one out may be read first, and the copy back it
//!   asks for needs the twin as much;
//! - an unordered view of the texture in a table a draw or a dispatch has;
//! - its creation, where the title makes it in unordered access: no barrier says
//!   so then.
//!
//! A slot of the view heap written with an unordered view before that waits for the
//! twin as for a host copy (`crate::descriptor::make_waiting`), and is made before
//! the submission that brings the barrier runs: a shader that picks the view by
//! index finds it.
//!
//! A twin the card has no room for, or for the buffer or the second texture one with a
//! stencil plane needs, is asked for again by the title's next barrier into unordered
//! access, by its layout or its access, not sooner than a quarter of a second after,
//! then twice as late each time. By no other use: the copy of the depth texture into its
//! twin stands at that barrier, and a twin made after one that found none would bring
//! zeros back.
//! It is not kept across a change of the render size: the texture it belongs to goes,
//! and the next one's is made at its first use. That is half a millisecond for a shadow
//! map and up to three for a frame's depth and stencil, on an RTX 4070 Laptop.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

use super::Twin;
use super::askagain::NotMade;
use crate::published::Published;

/// The first wait after a refusal for want of memory, and the longest, in
/// milliseconds.
const FIRST_MS: u64 = 250;
const MOST_MS: u64 = 8_000;

fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on_by_default("LEONIDA_TWIN_LATE");
        tracing::info!(on, "depth textures: the colour twins are made at their first use (LEONIDA_TWIN_LATE)");
        on
    })
}

/// Whether the twin of a texture the title makes in `layout` is made with it.
pub(super) fn at_once(layout: u32) -> bool {
    !on() || crate::barriers::unordered_layout(layout)
}

/// The place of a depth texture's twin.
pub(crate) struct LateTwin {
    twin: Published<Arc<Twin>>,
    /// Not asked for before this (`crate::host::now_ms`); [`u64::MAX`]: the host
    /// does not take it.
    not_before: AtomicU64,
    refusals: AtomicU32,
    /// [`LateTwin::keep_lit`].
    lit: AtomicBool,
}

/// Twins made at their first use since the start, the microseconds that took, and
/// the longest.
static MADE: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

pub(crate) fn made() -> [u64; 3] {
    MADE.each_ref().map(|n| n.load(Relaxed))
}

impl LateTwin {
    fn new(twin: Published<Arc<Twin>>) -> Arc<Self> {
        Arc::new(Self { twin, not_before: AtomicU64::new(0), refusals: AtomicU32::new(0), lit: AtomicBool::new(false) })
    }

    pub(super) fn to_come() -> Arc<Self> {
        Self::new(Published::new())
    }

    pub(super) fn there_from_the_start(twin: Arc<Twin>) -> Arc<Self> {
        Self::new(Published::of(twin))
    }

    /// What the title's shaders write of the texture is left out from here on, for as long as it lives
    /// (`crate::lamp_maps`): its barriers copy nothing into the twin and nothing back.
    pub(super) fn keep_lit(&self) {
        self.lit.store(true, Relaxed);
    }

    pub(crate) fn is_kept_lit(&self) -> bool {
        self.lit.load(Relaxed)
    }

    /// The twin, if it is made: one being made is waited for.
    pub(crate) fn there(&self) -> Option<&Arc<Twin>> {
        self.twin.get()
    }

    /// The same for a count: one being made is not waited for.
    pub(super) fn ready(&self) -> Option<&Arc<Twin>> {
        self.twin.ready()
    }

    /// Whether it is not made and may still be.
    pub(super) fn waits(&self) -> bool {
        self.twin.get().is_none() && self.not_before.load(Relaxed) != u64::MAX
    }

    /// The twin, made by `make` where it is not there; `published` runs once it
    /// can be read. `now`: `crate::host::now_ms`; `enters`: the title takes the texture
    /// into unordered access here, the one use that asks again after a refusal.
    pub(super) fn asked(
        &self,
        now: u64,
        enters: bool,
        make: impl FnOnce() -> Result<Option<Arc<Twin>>, NotMade>,
        published: impl FnOnce(),
    ) -> Option<&Arc<Twin>> {
        let refused = now < self.not_before.load(Relaxed) || !enters && self.refusals.load(Relaxed) != 0;
        if refused && self.twin.ready().is_none() {
            return None;
        }
        self.twin.get_or_make(
            || {
                let began = std::time::Instant::now();
                match make() {
                    Ok(Some(twin)) => {
                        let us = began.elapsed().as_micros() as u64;
                        MADE[0].fetch_add(1, Relaxed);
                        MADE[1].fetch_add(us, Relaxed);
                        MADE[2].fetch_max(us, Relaxed);
                        Some(twin)
                    }
                    Err(NotMade::ForRoom) => {
                        let wait = (FIRST_MS << self.refusals.fetch_add(1, Relaxed).min(8)).min(MOST_MS);
                        self.not_before.store(now + wait, Relaxed);
                        None
                    }
                    Ok(None) | Err(NotMade::ForGood) => {
                        self.not_before.store(u64::MAX, Relaxed);
                        None
                    }
                }
            },
            published,
        )
    }
}

#[cfg(test)]
pub(crate) mod device_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_twin_refused_for_room_is_asked_for_later_each_time_and_one_not_taken_never_again() {
        let late = LateTwin::to_come();
        let by = |now: u64, enters: bool, answer: NotMade| {
            let mut came = false;
            let there = late.asked(now, enters, || { came = true; Err(answer) }, || panic!("nothing was made")).is_some();
            assert!(!there);
            came
        };
        let asked = |now, answer| by(now, true, answer);
        assert!(late.waits());
        assert!(by(750, false, NotMade::ForRoom), "the first use of any kind asks");
        let mut now = 1_000;
        for wait in [500, 1_000, 2_000, 4_000, 8_000, 8_000] {
            assert!(!by(now, false, NotMade::ForRoom), "no other than a barrier into unordered access asks again");
            assert!(asked(now, NotMade::ForRoom) && late.waits());
            assert!(!asked(now + wait - 1, NotMade::ForRoom), "{wait}");
            now += wait;
        }
        assert!(asked(now, NotMade::ForGood));
        assert!(!late.waits() && !asked(u64::MAX - 1, NotMade::ForRoom) && late.there().is_none());
    }

    /// Depth textures of the sizes the title has, on the card: made alone, their twin at
    /// the title's barrier into unordered access or at a view's use, and what that takes.
    #[test]
    #[ignore = "requires a D3D12 device"]
    fn a_depth_texture_gets_its_twin_at_its_first_unordered_use() {
        use super::super::*;
        const DEPTH_WRITE: u32 = 0x10;
        const UNORDERED: u32 = 0x8;
        const READ: u32 = 0xC0;
        let _host = crate::host::host().expect("a D3D12 device");
        let heap = crate::descriptor::test_view_heap();
        let slots = heap.host().expect("a host heap");
        let on_card = HeapProperties { kind: 1, cpu_pages: 0, pool: 0, creation_nodes: 0, visible_nodes: 0 };
        // D16, D32, D32 with stencil (the title's formats 55, 40, 20).
        for (side, layers, format, by_view) in
            [(512, 1, 55, false), (512, 3, 55, false), (1024, 1, 55, true), (2048, 1, 40, false), (1712, 1, 20, false), (3840, 1, 40, true)]
        {
            let memory = vec![0u8; 4096];
            let desc = ResourceDesc {
                dimension: 3,
                alignment: 0,
                width: side,
                height: if side > 1024 && side != 2048 { side as u32 * 9 / 16 } else { side as u32 },
                depth_or_array_size: layers,
                mip_levels: 1,
                format,
                sample_count: 1,
                sample_quality: 0,
                layout: 0,
                flags: 6,
            };
            let title = new_resource(desc, on_card, 0, Backing::Address(memory.as_ptr().cast_mut()), 4, std::ptr::null(), &[]);
            let this: This = std::ptr::from_ref::<Resource>(&title).cast();
            textures().insert(this as usize);
            let mut record = [0u64; 4];
            let handle = record.as_mut_ptr() as u64;
            // The title writes the view as it makes the texture: nothing is made for it.
            crate::descriptor::create_uav(std::ptr::null(), this, std::ptr::null(), std::ptr::null(), handle);
            assert!(host_waits(this) && !twin_waits(this));
            // Drawn into and read: the host copy alone.
            let alone = std::time::Instant::now();
            assert!(host_resource(this).is_some());
            let alone = alone.elapsed();
            assert!(!host_waits(this) && twin_waits(this) && twin_there(this).is_none());
            assert_eq!(crate::barriers::test_twin_copies(this as usize, DEPTH_WRITE, READ), Vec::<bool>::new());
            slots.mirror(2, handle, false);
            assert!(!slots.keeps(2) && twin_waits(this), "a slot written with the view waits");
            let before = made();
            if by_view {
                // A dispatch has the view in a table.
                slots.mirror(2, handle, true);
                assert!(slots.keeps(2));
            }
            assert_eq!(crate::barriers::test_twin_copies(this as usize, DEPTH_WRITE, UNORDERED), [true], "given what the texture holds");
            let us = made()[1] - before[1];
            assert!(!twin_waits(this) && twin_there(this).is_some() && made()[0] == before[0] + 1);
            slots.mirror(2, handle, false);
            assert!(slots.keeps(2), "and is made once the twin is there");
            assert_eq!(crate::barriers::test_twin_copies(this as usize, UNORDERED, READ), [false], "and back");
            println!("{side} x{layers} f{format}: the texture {} us, its twin {us} us", alone.as_micros());
        }
        // A list read before the one that enters unordered access: the copy back is not lost.
        let memory = vec![0u8; 4096];
        let desc = ResourceDesc { dimension: 3, alignment: 0, width: 256, height: 256, depth_or_array_size: 1, mip_levels: 1, format: 55, sample_count: 1, sample_quality: 0, layout: 0, flags: 6 };
        for (layout, late) in [(4, true), (3, false)] {
            let title = new_resource(desc, on_card, 0, Backing::Address(memory.as_ptr().cast_mut()), layout, std::ptr::null(), &[]);
            let this: This = std::ptr::from_ref::<Resource>(&title).cast();
            textures().insert(this as usize);
            assert!(host_resource(this).is_some());
            assert_eq!(twin_waits(this), late, "made in unordered access: at once");
            assert_eq!(crate::barriers::test_twin_copies(this as usize, UNORDERED, READ), [false]);
        }
        // The card is full at the first use, for the twin, the buffer a stencil plane goes through or the depth plane's
        // twin: the texture is there all the same, and a use a little later has the twin whole.
        for (format, refused) in [(55, askagain::TWIN), (20, askagain::THROUGH), (20, askagain::PLANE)] {
            let desc = ResourceDesc { format, ..desc };
            let title = new_resource(desc, on_card, 0, Backing::Address(memory.as_ptr().cast_mut()), 4, std::ptr::null(), &[]);
            let this: This = std::ptr::from_ref::<Resource>(&title).cast();
            textures().insert(this as usize);
            askagain::NO_ROOM_FOR.set(refused);
            let into = || crate::barriers::test_twin_copies(this as usize, DEPTH_WRITE, UNORDERED).len();
            assert!(host_resource(this).is_some() && into() == 0 && twin_waits(this));
            askagain::NO_ROOM_FOR.set(0);
            assert_eq!(into(), 0, "not asked at every use");
            std::thread::sleep(std::time::Duration::from_millis(300));
            assert_eq!(crate::barriers::test_twin_copies(this as usize, UNORDERED, READ), Vec::<bool>::new(), "nothing was given to it: nothing comes back");
            assert_eq!((into(), twin_waits(this)), (1, false), "f{format}, refused {refused}");
            let twin = twin_there(this).expect("its twin");
            assert_eq!((twin.through.is_some(), twin.plane.is_some()), (format == 20, format == 20));
        }
    }

    #[test]
    fn a_texture_made_in_unordered_access_has_its_twin_at_once() {
        // UNORDERED_ACCESS, and the queues' own.
        assert!([3, 20, 26].into_iter().all(crate::barriers::unordered_layout));
        // Any use, none, a target, depth written and read, read by shaders.
        assert!(![0, u32::MAX, 2, 4, 5, 6, 18, 24].into_iter().any(crate::barriers::unordered_layout));
    }
}
