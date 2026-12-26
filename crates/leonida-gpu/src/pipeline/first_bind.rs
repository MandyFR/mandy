//! A pipeline's first bind is made by one thread alone.
//!
//! The title records several lists at once, so two threads can call
//! `SetPipelineState` for a pipeline just made at the same moment. D3D12 lets
//! them, but on NVIDIA (drivers 621.24 and 621.47, RTX 3080 to RTX 5060 Ti)
//! such pairs were seen to fault together on one object of the driver's:
//! `nvwgf2umx.dll` reading 0x444 from a null pointer, or a fast fail
//! (0xC0000409) a moment later. The driver seems to finish a pipeline at its
//! first bind and not to guard that against a second thread. Here one thread
//! binds a new pipeline first while others that bind the same one wait; every
//! bind after that costs one load.
//!
//! On NVIDIA first binds of different pipelines with a shader in common take
//! turns too: with a lock a pipeline the fault was still reported (RTX 5060
//! and 5060 Ti with DLSS frame generation, 621.47), and such pipelines can
//! share an object of the driver's, which a lock by address does not see. One
//! turn for all pipelines was seen to cost 100 ms where many new ones came at
//! once.
//!
//! `LEONIDA_PSO_FIRST_BIND_LOCK`: `0` off, `pso` those of one pipeline alone,
//! `all` one turn for all. The fault was not seen here and the cause is a
//! guess: a precaution. Adapted from GPL-3.0-or-later ports (docs/credits.md).

use std::sync::atomic::{
    AtomicBool,
    Ordering::{Acquire, Release},
};
use std::sync::{Mutex, OnceLock};

/// Whether a bind of the pipeline has returned.
#[derive(Default)]
pub(crate) struct FirstBind(AtomicBool);

/// The locks, shared by address or by shader: first binds that have nothing in common mostly run side by side.
const STRIPES: usize = 256;
static LOCKS: [Mutex<()>; STRIPES] = [const { Mutex::new(()) }; STRIPES];

/// Which first binds wait for each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turns {
    /// None.
    Off,
    /// Those of one pipeline.
    Pipeline,
    /// Those of pipelines with a shader in common.
    Shaders,
    /// All.
    All,
}

fn turns() -> Turns {
    static TURNS: OnceLock<Turns> = OnceLock::new();
    *TURNS.get_or_init(|| turns_of(std::env::var("LEONIDA_PSO_FIRST_BIND_LOCK").ok().as_deref(), leonida_shader::emit::host_nvidia()))
}

/// The switch saying `asked`, with an NVIDIA card (`nvidia`) or another; a word that is none of its own is not heard.
fn turns_of(asked: Option<&str>, nvidia: bool) -> Turns {
    match asked.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => Turns::Off,
        "pso" => Turns::Pipeline,
        "all" => Turns::All,
        _ if nvidia => Turns::Shaders,
        _ => Turns::Pipeline,
    }
}

/// The lock of `key`, mixed: an address' low bits are its alignment.
fn stripe(key: u64) -> usize {
    ((key >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - STRIPES.trailing_zeros())) as usize
}

/// The locks a first bind takes: of the pipeline at `address`, made of the shaders with these hashes (one or two; none
/// past the second). In order, each once, so that no two threads wait for each other.
fn stripes<'a>(turns: Turns, address: usize, shaders: impl IntoIterator<Item = &'a str>) -> [Option<usize>; 2] {
    let one = |stripe| [Some(stripe), None];
    match turns {
        Turns::Off => [None; 2],
        Turns::Pipeline => one(stripe(address as u64)),
        Turns::All => one(0),
        Turns::Shaders => {
            let mut of = shaders.into_iter().map(|hash| stripe(leonida_core::title_code::fnv1a(hash.as_bytes())));
            match (of.next(), of.next()) {
                (Some(a), Some(b)) if a != b => [Some(a.min(b)), Some(a.max(b))],
                (Some(a), _) => one(a),
                (None, _) => one(stripe(address as u64)),
            }
        }
    }
}

impl FirstBind {
    /// Runs `bind` of the pipeline at `address`, made of `shaders` (their hashes), alone until one has returned.
    #[inline]
    pub(crate) fn run<'a>(&self, address: usize, shaders: impl IntoIterator<Item = &'a str>, bind: impl FnOnce()) {
        // (Acquire: what the first bind did comes before this one.)
        if self.0.load(Acquire) {
            return bind();
        }
        match turns() {
            Turns::Off => bind(),
            turns => self.alone(stripes(turns, address, shaders), bind),
        }
    }

    #[cold]
    #[inline(never)]
    fn alone(&self, stripes: [Option<usize>; 2], bind: impl FnOnce()) {
        let _held = stripes.map(|s| s.map(|s| LOCKS[s].lock().unwrap_or_else(|e| e.into_inner())));
        bind();
        self.0.store(true, Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    const ADDRESS: usize = 0x7ff0_1234_5670;
    const PIXEL: &str = "7c649c422f6208e4";

    /// The most binds that ran at once, of eight threads', each a first bind of a pipeline of its own.
    fn at_once(stripes_of: impl Fn(usize) -> [Option<usize>; 2] + Sync) -> usize {
        let (inside, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for i in 0..8 {
                let (inside, most, start, stripes_of) = (&inside, &most, &start, &stripes_of);
                scope.spawn(move || {
                    let first = FirstBind::default();
                    start.wait();
                    first.alone(stripes_of(i), || {
                        most.fetch_max(inside.fetch_add(1, SeqCst) + 1, SeqCst);
                        std::thread::sleep(std::time::Duration::from_millis(2));
                        inside.fetch_sub(1, SeqCst);
                    });
                    assert!(first.0.load(SeqCst));
                });
            }
        });
        most.into_inner()
    }

    #[test]
    fn the_first_binds_of_one_pipeline_never_overlap() {
        assert_eq!(at_once(|_| stripes(Turns::Pipeline, ADDRESS, [])), 1);
        assert_eq!(at_once(|i| stripes(Turns::All, ADDRESS + i * 0x100, [])), 1);
    }

    /// Two pipelines at addresses of their own, one pixel shader for both.
    #[test]
    fn the_first_binds_of_pipelines_with_one_shader_never_overlap() {
        let vertex = ["7affbd5bbaa830f3", "9d0d11bffca13720"];
        assert_eq!(at_once(|i| stripes(Turns::Shaders, ADDRESS + i * 0x100, [vertex[i % 2], PIXEL])), 1);
    }

    /// The other way round for each second thread: were the locks not taken in one order, these would stand for good.
    #[test]
    fn the_locks_are_taken_in_one_order_and_each_once() {
        let other = "7affbd5bbaa830f3";
        let pair = |a, b| stripes(Turns::Shaders, ADDRESS, [a, b]);
        assert_eq!(pair(PIXEL, other), pair(other, PIXEL));
        let [Some(low), Some(high)] = pair(PIXEL, other) else { panic!("two shaders, two locks") };
        assert!(low < high);
        assert_eq!(pair(PIXEL, PIXEL), stripes(Turns::Shaders, ADDRESS, [PIXEL]));
        assert_eq!(at_once(|i| if i % 2 == 0 { pair(PIXEL, other) } else { pair(other, PIXEL) }), 1);
        assert_eq!(stripes(Turns::Shaders, ADDRESS, []), stripes(Turns::Pipeline, ADDRESS, []), "no shader known");
        assert_eq!(stripes(Turns::Off, ADDRESS, [PIXEL]), [None; 2]);
    }

    #[test]
    fn nvidias_cards_go_by_the_shaders_and_the_switch_by_its_words() {
        for asked in [None, Some(""), Some("1"), Some(" on ")] {
            assert_eq!([true, false].map(|nvidia| turns_of(asked, nvidia)), [Turns::Shaders, Turns::Pipeline], "{asked:?}");
        }
        for nvidia in [true, false] {
            assert_eq!([" PSO\r", "All", "0", "off"].map(|w| turns_of(Some(w), nvidia)), [Turns::Pipeline, Turns::All, Turns::Off, Turns::Off]);
        }
    }

    #[test]
    fn a_bind_after_the_first_takes_no_lock() {
        let first = FirstBind::default();
        first.alone(stripes(Turns::Shaders, ADDRESS, [PIXEL]), || {});
        // All held here by this very thread: one taken again would never return.
        let _held: Vec<_> = LOCKS.iter().map(|l| l.lock().unwrap_or_else(|e| e.into_inner())).collect();
        let mut ran = false;
        first.run(ADDRESS, std::iter::from_fn(|| -> Option<&str> { panic!("nothing is asked of its shaders") }), || ran = true);
        assert!(ran);
    }

    #[test]
    fn aligned_addresses_spread_over_the_locks() {
        let used: std::collections::HashSet<usize> = (0..1024).map(|i| stripe(0x1_2340_0000 + i * 0x100)).collect();
        assert!(used.iter().all(|&s| s < STRIPES) && used.len() > STRIPES / 2, "{} used", used.len());
    }
}
