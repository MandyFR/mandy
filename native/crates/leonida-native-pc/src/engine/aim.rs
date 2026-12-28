//! How much of the scene the engine takes up while the player aims, for who asks for it (`LEONIDA_NATIVE_AIM_KEEPS=1`).
//!
//! What is loaded and drawn is chosen by distances that grow with the zoom, and by a margin on top of that for the first ten frames of aiming. So
//! each pull of the trigger brings in a lot at once, and so does letting go of it again, which can show as long frames. With this an aim over the shoulder
//! leaves the distances as they are, and so does the way back from its zoom. A scope (narrower than 35 degrees) has the engine's own.
//!
//! Off by itself: things far away have a little less detail while one aims than the engine gives them. (Origin: NOTICE.md.)
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering, Ordering::Relaxed};
use std::time::Instant;

/// The engine's factor for a zoom (`fn(f32) -> f32`), and where the scene's choice asks for it.
const FACTOR: usize = 0x329_8360;
const ASKS: (usize, [u8; 5]) = (0x3E5_7405, [0xE8, 0x56, 0x0F, 0x44, 0xFF]);
/// Where it writes the margin of the first frames.
const MARGIN: (usize, [u8; 8]) = (0x3E5_7433, [0xC5, 0xFA, 0x11, 0x05, 0xCD, 0x23, 0xE1, 0x02]);
/// 1 while the player aims. (The engine reads it right behind that call.)
const AIMS: usize = 0x98D_7819;

const IDLE: u64 = 0;
const AIMING: u64 = u64::MAX;
/// The way back took 374 to 382 ms the three times it was measured. A camera that stops or is another does not keep the distances for longer.
const MAX_RETURN_US: u64 = 400_000;

/// The same camera is asked about on several threads: one word, one of the two above or the time at which the way back is over.
#[derive(Default)]
struct Selection(AtomicU64);

impl Selection {
    fn sample(&self, aim: u8, fov: f32, native: f32, now_us: u64) -> f32 {
        let mut old = self.0.load(Relaxed);
        loop {
            let next = if aim == 1 {
                AIMING
            } else if aim != 0
                || !fov.is_finite()
                || fov < 35.0
                || !native.is_finite()
                || native <= 1.0
            {
                IDLE
            } else if old == AIMING && fov < 40.0 {
                // (Only the end of an aim begins it.)
                now_us + MAX_RETURN_US
            } else if old != AIMING && now_us < old {
                old
            } else {
                IDLE
            };
            if old != next {
                if let Err(actual) = self.0.compare_exchange_weak(old, next, Relaxed, Relaxed) {
                    old = actual;
                    continue;
                }
            }
            return if next != IDLE && native > 1.0 {
                1.0
            } else {
                native
            };
        }
    }
}

fn scale(aim: u8, fov: f32, native: f32) -> f32 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    static CAMERA: Selection = Selection(AtomicU64::new(IDLE));
    CAMERA.sample(aim, fov, native, START.elapsed().as_micros() as u64)
}

static BASE: AtomicUsize = AtomicUsize::new(0);

extern "system" fn factor(fov: f32) -> f32 {
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: put in place for the program mapped there, whose function and byte these are ([`install`]).
    let (native, aim) = unsafe {
        let engines: extern "system" fn(f32) -> f32 = std::mem::transmute(base + FACTOR);
        (engines(fov), ((base + AIMS) as *const u8).read_volatile())
    };
    scale(aim, fov, native)
}

/// Without it the game runs as it did: code that is not as expected is only told.
///
/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(base: usize) {
    if !leonida_core::switch::on("LEONIDA_NATIVE_AIM_KEEPS") {
        return;
    }
    const WHAT: &str = "the margin for aiming";
    BASE.store(base, Ordering::Release);
    // SAFETY: by contract; the bytes are compared. The margin goes first: if the call does not fit, it comes back.
    let put = unsafe {
        super::change(base, MARGIN.0, &MARGIN.1, &[0x90; 8], WHAT).and_then(|()| {
            leonida_native_loader::call_site(base + ASKS.0, &ASKS.1, factor as *const () as usize).map_err(|why| {
                let back = super::change(base, MARGIN.0, &[0x90; 8], &MARGIN.1, WHAT);
                format!("the engine: the distances for aiming at +{:#x}: {why}{}", ASKS.0, back.err().unwrap_or_default())
            })
        })
    };
    match put {
        Ok(()) => tracing::info!("the engine: aiming over the shoulder leaves the distances as they are (LEONIDA_NATIVE_AIM_KEEPS)"),
        Err(why) => tracing::warn!("{why}; aiming stays as it was"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_and_short_zoom_keep_previous_behavior() {
        let s = Selection::default();
        for native in [1.0, 1.0382345, 1.1380424, 1.3116765, 1.8683966, 4.0] {
            assert_eq!(s.sample(0, 43.60, native, 0), native);
            assert_eq!(s.sample(1, 43.60, native, 1), 1.0);
            assert_eq!(s.sample(0, 43.60, native, 2), native);
            assert_eq!(s.sample(2, 43.60, native, 3), native);
        }
        assert_eq!(s.sample(1, 35.05, 0.9, 4), 0.9);
    }

    #[test]
    fn returns_as_soon_as_native_scale_recovers() {
        let s = Selection::default();
        assert_eq!(s.sample(0, 35.05, 1.312, 0), 1.312);
        assert_eq!(s.sample(1, 35.05, 1.312, 1), 1.0);
        assert_eq!(s.sample(0, 35.05, 1.312, 2), 1.0);
        assert_eq!(s.sample(0, 40.15, 1.134, 266_002), 1.0);
        assert_eq!(s.sample(0, 44.78, 1.005, 360_002), 1.0);
        assert_eq!(s.sample(0, 45.99, 1.0, 382_002), 1.0);
        assert_eq!(s.sample(0, 35.05, 1.312, 390_002), 1.312);
    }

    #[test]
    fn reaim_cancels_and_only_a_new_release_restarts_the_clock() {
        let s = Selection::default();
        s.sample(1, 35.05, 1.312, 0);
        assert_eq!(s.sample(0, 35.05, 1.312, 10_000), 1.0);
        assert_eq!(s.sample(1, 38.03, 1.202, 210_000), 1.0);
        assert_eq!(s.sample(0, 35.05, 1.312, 310_000), 1.0);
        assert_eq!(s.sample(0, 35.05, 1.312, 410_000), 1.0);
        assert_eq!(s.sample(0, 35.05, 1.312, 709_999), 1.0);
        assert_eq!(s.sample(0, 35.05, 1.312, 710_000), 1.312);
        assert_eq!(s.sample(0, 35.05, 1.312, 720_000), 1.312);
    }

    #[test]
    fn other_views_do_not_start_a_hold() {
        for fov in [20.0, 34.9, 40.0, 43.60, f32::NAN] {
            let s = Selection::default();
            s.sample(1, fov, 1.31, 0);
            assert_eq!(s.sample(0, fov, 1.31, 1), 1.31);
        }
    }
}
