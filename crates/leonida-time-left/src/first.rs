//! What the native engine's preparation takes on a PC nobody has timed yet.
//!
//! Its two steps both keep the processor busy on nearly all of its threads, so how fast a PC goes at the first tells how fast it goes at the second. By how
//! much the two differ depends on the card's driver, whose compiler does the second.

/// What one thread took where a maker's cards were timed (seconds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    /// A program of `render.pack`.
    pub program: f64,
    /// All of its pipelines, and one unit of what they cost (`Pipelines::work`).
    pub list: f64,
    pub unit: f64,
    /// The pack that NVIDIA's cards have beside the other (`render.packed.pack`) takes as long as so many of the programs.
    pub beside: f64,
}

/// By what stands in the word for a kind of card (`leonida-native card`), the first that fits. Of PCs nobody has timed both steps with a card that is not NVIDIA's: those go
/// by these until they know their own.
const MEASURED: [(&str, Measured); 2] = [
    // An M4 Max with nothing in D3DMetal's store: 26,422 programs in 464 s on 13 threads. Behind them the pipelines on 12 threads, twice: 110,143 (12.89 million
    // units) in 368 s, and 109,956 with shorter programs (11.04 million) in 333.
    ("-mac", Measured { program: 0.228, list: 4200.0, unit: 0.35e-3, beside: 0.0 }),
    // Three PCs, the middle between them: the programs, the pack beside them, and the pipelines behind (10.7 to 10.9 million units). An RTX 5070 Ti beside 28 threads:
    // 184 to 200 s on 27 (eight times), 42 to 50 s, 583 s on 26. An RTX 4060 beside 16 (a Ryzen 7 5800X3D): 320, 75, 918 on 14. An RTX 5090 beside 32 (a Core
    // i9-14900KS): 230 for the first two together, 474 on 30. Each is within a tenth of this.
    ("", Measured { program: 0.19, list: 13_500.0, unit: 1.25e-3, beside: 6250.0 }),
];

impl Measured {
    pub fn of(kind: &str) -> Measured {
        MEASURED.iter().find(|(of, _)| kind.contains(of)).expect("the last fits all").1
    }

    /// How many times as long a thread takes on this PC, where `threads` of them make a program in `secs` seconds.
    fn slower(&self, secs: f64, threads: usize) -> f64 {
        secs * threads.max(1) as f64 / self.program
    }

    /// The seconds all the pipelines take on `compile` threads of such a PC.
    pub fn list_behind(&self, secs: f64, threads: usize, compile: usize) -> f64 {
        self.list * self.slower(secs, threads) / compile.max(1) as f64
    }

    /// The seconds a unit of them takes there.
    pub fn unit_behind(&self, secs: f64, threads: usize, compile: usize) -> f64 {
        self.unit * self.slower(secs, threads) / compile.max(1) as f64
    }
}

/// What to go by where a start before took `before` and `foreseen` is what this PC should take. The one before goes first, for it knows this PC's driver; but not
/// where it is less than a third: then the driver had most of it from somewhere. (One that knew every pipeline had 52 s noted. Behind the next update, with new
/// programs, they took six minutes, and "44 s" were said all the while.)
pub fn plausible(before: Option<f64>, foreseen: f64) -> f64 {
    before.filter(|before| before * 3.0 >= foreseen).unwrap_or(foreseen)
}
