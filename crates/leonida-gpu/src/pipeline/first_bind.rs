//! A pipeline's first bind is made by one thread alone.
//!
//! The title records several lists at once, so two threads can call
//! `SetPipelineState` for a pipeline just made at the same moment. D3D12 lets
//! them, but on NVIDIA (drivers 621.24 and 621.47, RTX 3080 to RTX 5050) such
//! pairs were seen to fault together on one object of the driver's:
//! `nvwgf2umx.dll` reading 0x444 from a null pointer, or a fast fail
//! (0xC0000409) a moment later. The driver seems to finish a pipeline at its
//! first bind and not to guard that against a second thread. Here one thread
//! binds a new pipeline first while others that bind the same one wait; every
//! bind after that costs one load. `LEONIDA_PSO_FIRST_BIND_LOCK=0` turns it
//! off. The fault was not seen here: a precaution. Adapted from a
//! GPL-3.0-or-later port (docs/credits.md).

use std::sync::atomic::{
    AtomicBool,
    Ordering::{Acquire, Release},
};
use std::sync::{Mutex, OnceLock};

/// Whether a bind of the pipeline has returned.
#[derive(Default)]
pub(crate) struct FirstBind(AtomicBool);

/// The locks, shared by address: first binds of different pipelines mostly
/// run side by side.
const STRIPES: usize = 64;
static LOCKS: [Mutex<()>; STRIPES] = [const { Mutex::new(()) }; STRIPES];

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_PSO_FIRST_BIND_LOCK"))
}

/// The lock of the pipeline at `address` (its low bits are its alignment).
fn stripe(address: usize) -> usize {
    ((address as u64 >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - STRIPES.trailing_zeros())) as usize
}

impl FirstBind {
    /// Runs `bind` of the pipeline at `address`, alone until one has returned.
    #[inline]
    pub(crate) fn run(&self, address: usize, bind: impl FnOnce()) {
        // (Acquire: what the first bind did comes before this one.)
        if self.0.load(Acquire) || !on() {
            return bind();
        }
        self.alone(address, bind);
    }

    #[cold]
    #[inline(never)]
    fn alone(&self, address: usize, bind: impl FnOnce()) {
        let _held = LOCKS[stripe(address)].lock().unwrap_or_else(|e| e.into_inner());
        bind();
        self.0.store(true, Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    #[test]
    fn the_first_binds_of_one_pipeline_never_overlap() {
        let first = FirstBind::default();
        let (inside, most, made) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    start.wait();
                    first.alone(0x7ff0_1234_5670, || {
                        most.fetch_max(inside.fetch_add(1, SeqCst) + 1, SeqCst);
                        std::thread::sleep(std::time::Duration::from_millis(2));
                        inside.fetch_sub(1, SeqCst);
                        made.fetch_add(1, SeqCst);
                    });
                });
            }
        });
        assert_eq!((most.load(SeqCst), made.load(SeqCst)), (1, 8));
        assert!(first.0.load(SeqCst));
    }

    #[test]
    fn a_bind_after_the_first_takes_no_lock() {
        let first = FirstBind::default();
        let address = 0x7ff0_1234_5670;
        first.run(address, || {});
        // Held here by this very thread: taken again, it would never return.
        let _held = LOCKS[stripe(address)].lock().unwrap_or_else(|e| e.into_inner());
        if on() {
            assert!(first.0.load(SeqCst));
        }
        let mut ran = false;
        first.run(address, || ran = true);
        assert!(ran);
    }

    #[test]
    fn aligned_addresses_spread_over_the_locks() {
        let used: std::collections::HashSet<usize> = (0..256).map(|i| stripe(0x1_2340_0000 + i * 0x100)).collect();
        assert!(used.iter().all(|&s| s < STRIPES) && used.len() > STRIPES / 2, "{} used", used.len());
    }
}
