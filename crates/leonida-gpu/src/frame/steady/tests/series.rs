//! A long series of frame waits as the title's threads make them, scene by
//! scene, for any clock that answers them, and the sum of its answers: two
//! clocks with one sum have answered every wait of it the same. Nothing here
//! knows whose clock it is, so the series runs over other code as it stands.

/// An answer to a wait; times in nanoseconds.
pub struct Answer {
    pub tick: u64,
    pub timed_out: bool,
    /// How long it waits, and the part of it the controller added.
    pub planned: u64,
    pub extra: u64,
    /// The controller's interval after it, in microseconds.
    pub interval_us: u32,
}

/// Times in nanoseconds since the clock began.
pub trait Waits {
    /// The title's interval is `us` microseconds from `now` on.
    fn cap(&mut self, now: u64, us: u64);
    /// A wait for the event `kind` begins at `now` and ends `late` after it
    /// is due.
    fn wait(&mut self, kind: u32, now: u64, limit: u64, generating: bool, late: u64) -> Answer;
}

#[derive(Debug, PartialEq, Eq)]
pub struct Sum {
    /// Flips the controller held, and for how many microseconds in all.
    pub held: u32,
    pub held_us: u64,
    /// Over every field of every answer (FNV-1a).
    pub digest: u64,
}

struct Random(u64);

impl Random {
    /// 0 to `below` less one.
    fn next(&mut self, below: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % below
    }

    fn between(&mut self, low: u64, high: u64) -> u64 {
        low + self.next(high - low + 1)
    }
}

/// `scenes` scenes of 60 to 900 frames. A frame is made in a time about the
/// scene's own by the threads before the submit thread, which start on it
/// when the submit thread takes the one before; the submit thread then works
/// on it, polls the origin, and waits for the flip.
pub fn run(clock: &mut impl Waits, seed: u64, scenes: u32) -> Sum {
    let mut r = Random(seed);
    let mut sum = Sum {
        held: 0,
        held_us: 0,
        digest: 0xcbf2_9ce4_8422_2325,
    };
    let (mut took, mut went) = (0, 0);
    for _ in 0..scenes {
        let make = r.between(1_500, 60_000);
        let own = r.between(1_000, 20_000);
        let swing = r.between(0, 350);
        let alternates = r.next(4) == 0;
        let hitches = r.next(3) == 0;
        let generating = r.next(8) == 0;
        if r.next(6) == 0 {
            clock.cap(went, [8_333, 16_667, 25_000, 33_333][r.next(4) as usize]);
        }
        if r.next(5) == 0 {
            // A loading.
            went += r.between(200, 2_000) * 1_000_000;
        }
        for frame in 0..r.between(60, 900) {
            let share = if alternates {
                1_000 - swing + 2 * swing * (frame % 2)
            } else {
                r.between(1_000 - swing, 1_000 + swing)
            };
            let hitch = if hitches && r.next(90) == 0 {
                r.between(10_000, 180_000)
            } else {
                0
            };
            let made = make * share + hitch * 1_000;
            took = went.max(took + made);
            let now = took + own * r.between(900, 1_100);
            let late = match r.next(150) {
                0 => r.between(500_000, 9_000_000),
                _ => r.next(300_000),
            };
            let limit = match r.next(40) {
                0 => 4_000_000,
                1 => 20_000_000,
                _ => 100_000_000,
            };
            let other = r.next(3) as u32;
            for (kind, limit) in [(0, 0), (other, 40_000_000 * u64::from(other & 1)), (2, limit)] {
                if (kind, limit) == (2, 0) {
                    continue;
                }
                let a = clock.wait(kind, now, limit, generating, late);
                if kind == 2 {
                    went = now + a.planned + late;
                    sum.held += u32::from(a.extra != 0);
                    sum.held_us += a.extra / 1_000;
                }
                let fields = [
                    a.tick,
                    u64::from(a.timed_out),
                    a.planned,
                    a.extra,
                    u64::from(a.interval_us),
                ];
                for byte in fields.into_iter().flat_map(u64::to_le_bytes) {
                    sum.digest = (sum.digest ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
                }
            }
        }
    }
    sum
}
