//! BCPack through the `fast-bcpack` crate (MIT or Apache-2.0), with our
//! decoder ([`crate::bcpack`]) as the reference and the fallback.
//!
//! The crate reads the same table file and decodes the same streams; it
//! steps the lanes in AVX2 vectors where the CPU has them. Its output is
//! checked byte for byte against ours (tests below: generated streams for
//! BC1 and BC3-BC7, the shipped tables and random ones, streams cut short,
//! padded, damaged and random): wherever both decode, the bytes are the same.
//! Where it refuses a stream ours takes (it checks that every lane ends in a
//! legal state and used its bytes, and turns damaged streams away that ours
//! decodes), our decoder runs instead and the request gets our bytes. BC2
//! (which ours does not handle) and the old BC7 dictionary reading
//! (`LEONIDA_BCPACK_OLD_BC7=1`) always go to ours.
//!
//! One kind of stream is not ours either way: valid streams that ours turns
//! away ("the stream ends early or is corrupt") and the crate decodes. Its
//! encoder makes them when lanes start or change fragments in the same round
//! (fragments of a few symbols, nearly always); the two decoders then hand a
//! round's 8 bytes to the lanes in a different order. Ours fails such a
//! request, the crate fills it. Telling them apart would take our decoder's
//! whole lane pass, so they are left to the crate.
//!
//! This lives apart from `bcpack.rs`, whose source the dstorage store keys
//! its entries by ([`crate::bcpack::IDENTITY`]): the store adds
//! [`CRATE_VERSION`] only while the crate decodes, so with it off the store
//! is ours alone, as before. A panic in the crate is caught, and ours takes
//! the stream.

use crate::bcpack::{self, Error, Tables};

/// The table file, as `bcpack.rs` ships it.
const BUILTIN: &[u8] = include_bytes!("bcpack-tables.bin");

/// The crate's tables, parsed from the same file as ours.
pub struct Fast(fast_bcpack::Tables);

impl Fast {
    /// From the table file leonida ships with.
    pub fn builtin() -> Result<Fast, String> {
        Fast::parse(BUILTIN)
    }

    /// From a table file (see [`Tables::parse`]); the crate checks that its
    /// rANS models are the hardware's.
    pub fn parse(bytes: &[u8]) -> Result<Fast, String> {
        fast_bcpack::Tables::parse(bytes).map(Fast).map_err(|e| e.to_string())
    }
}

/// `LEONIDA_FAST_BCPACK`: `0`, `off`, `false` or `no` keeps our decoder for
/// every request; anything else (or unset) lets the crate decode. Off as well
/// with `LEONIDA_BCPACK_OLD_BC7=1`, which only our decoder reads.
pub fn enabled() -> bool {
    std::env::var("LEONIDA_FAST_BCPACK").map_or(true, |v| switch_on(&v)) && !bcpack::old_bc7_reading()
}

fn switch_on(v: &str) -> bool {
    !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no")
}

/// The crate's version: the decoded-result store keys its entries by it
/// when the crate decodes (`dstorage/store.rs`).
pub const CRATE_VERSION: &str = fast_bcpack::VERSION;

/// Which decoder served a stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Served {
    /// The crate decoded it.
    Fast,
    /// Ours, as asked (no crate, or a format it was not checked on).
    Ours,
    /// Ours, after the crate refused the stream.
    Fallback,
    /// Ours, after the crate panicked on the stream.
    Panicked,
}

/// [`bcpack::decode`], by the crate when `fast` is given and the format is
/// one it was checked on, else (and whenever the crate refuses the stream or
/// panics) by ours. `tables` and `fast` must come from the same table file.
///
/// Which streams ours would have refused among those the crate decodes
/// cannot be told without decoding them twice: they count as `Fast`.
pub fn decode(bc: u8, src: &[u8], dst: &mut [u8], tables: &Tables, fast: Option<&Fast>) -> Result<Served, Error> {
    let fast = fast.filter(|_| matches!(bc, 1 | 3..=7));
    decode_with(bc, src, dst, tables, fast.map(|f| move |dst: &mut [u8]| fast_bcpack::decode(bc, src, dst, &f.0).is_ok()))
}

/// [`decode`] with the crate's call as `fast` (true: decoded), so a test can
/// make it panic.
fn decode_with(
    bc: u8,
    src: &[u8],
    dst: &mut [u8],
    tables: &Tables,
    fast: Option<impl FnOnce(&mut [u8]) -> bool>,
) -> Result<Served, Error> {
    let Some(fast) = fast else {
        return bcpack::decode(bc, src, dst, tables).map(|()| Served::Ours);
    };
    // The crate leaves `dst` untouched when it refuses; after a panic ours
    // writes every block again, or fails as it would have.
    let served = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fast(&mut *dst))) {
        Ok(true) => return Ok(Served::Fast),
        Ok(false) => Served::Fallback,
        Err(_) => Served::Panicked,
    };
    bcpack::decode(bc, src, dst, tables).map(|()| served)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fast_bcpack::encode::{self, Rng};
    use fast_bcpack::format::Mode;

    const MODES: [(u8, Mode); 6] =
        [(1, Mode::Bc1), (3, Mode::Bc3), (4, Mode::Bc4), (5, Mode::Bc5), (6, Mode::Bc6h), (7, Mode::Bc7)];

    /// The shipped tables, then tables of random values in the right shapes
    /// (the crate's generator: none of the format's constants).
    fn table_sets() -> Vec<(String, Vec<u8>)> {
        let mut sets = vec![("builtin".to_string(), BUILTIN.to_vec())];
        for seed in [1, 2, 0x5eed] {
            sets.push((format!("synthetic {seed}"), encode::synthetic_tables(seed)));
        }
        sets
    }

    fn ours(bc: u8, src: &[u8], blocks: usize, t: &Tables) -> Result<Vec<u8>, Error> {
        let mut out = vec![0u8; blocks * if matches!(bc, 1 | 4) { 8 } else { 16 }];
        bcpack::decode(bc, src, &mut out, t).map(|()| out)
    }

    fn theirs(bc: u8, src: &[u8], blocks: usize, t: &Fast) -> Result<Vec<u8>, String> {
        let mut out = vec![0u8; blocks * if matches!(bc, 1 | 4) { 8 } else { 16 }];
        fast_bcpack::decode(bc, src, &mut out, &t.0).map(|()| out).map_err(|e| e.to_string())
    }

    /// What the parity sweep met, per format.
    #[derive(Default, Debug)]
    struct Count {
        /// Both decoded, to the same bytes.
        same: usize,
        both_refuse: usize,
        /// The crate refused, ours decoded: [`decode`] serves ours.
        fallback: usize,
        /// Ours refused, the crate decoded: [`decode`] serves the crate's
        /// bytes where ours fails the request (see the module notes).
        only_theirs: usize,
    }

    /// Byte for byte against our decoder on every format we handle, every
    /// table set, valid streams of many sizes and fragment lengths, the same
    /// streams cut short, padded and with one bit flipped, and random bytes.
    /// Wherever both decode, the bytes are the same; wherever ours decodes,
    /// [`decode`] gives ours.
    #[test]
    fn same_bytes_as_ours() {
        let mut rng = Rng(0xb0c7_9ac4);
        let mut total = Count::default();
        for (name, bytes) in table_sets() {
            let ours_t = Tables::parse_with(&bytes, false).unwrap_or_else(|e| panic!("{name}: {e}"));
            let fast_t = Fast::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            for (bc, mode) in MODES {
                let block = if matches!(bc, 1 | 4) { 8 } else { 16 };
                let mut count = Count::default();
                let sizes = [(1, 1), (2, 3), (3, 17), (4, 255), (5, 256), (6, 257), (7, 1000), (8, 4096)];
                for (seed, blocks) in sizes {
                    for max_frag in [1, 7, 300, 5000] {
                        let (stream, _) =
                            encode::synthetic(mode, seed * 131 + max_frag as u64, blocks, max_frag, &fast_t.0);
                        let mut inputs = vec![stream.clone(), stream[..stream.len() - 1].to_vec()];
                        inputs.push(stream[..stream.len() / 2].to_vec());
                        let mut padded = stream.clone();
                        padded.extend([0, 0, 0, 7, 0xff]);
                        inputs.push(padded);
                        for _ in 0..6 {
                            let mut damaged = stream.clone();
                            let at = rng.below(stream.len() as u64) as usize;
                            damaged[at] ^= 1 << rng.below(8);
                            inputs.push(damaged);
                        }
                        inputs.push((0..stream.len()).map(|_| rng.next_u64() as u8).collect());
                        for (k, input) in inputs.iter().enumerate() {
                            let a = ours(bc, input, blocks, &ours_t);
                            let b = theirs(bc, input, blocks, &fast_t);
                            let what = format!("{name}, BC{bc}, {blocks} blocks, fragments up to {max_frag}, input {k}");
                            match (&a, &b) {
                                (Ok(a), Ok(b)) => {
                                    assert!(a == b, "{what}: the bytes differ");
                                    count.same += 1;
                                }
                                (Err(_), Err(_)) => count.both_refuse += 1,
                                (Ok(_), Err(_)) => count.fallback += 1,
                                (Err(_), Ok(_)) => count.only_theirs += 1,
                            }
                            let mut out = vec![0u8; blocks * block];
                            let got = decode(bc, input, &mut out, &ours_t, Some(&fast_t)).map(|_| out);
                            match (&a, got) {
                                (Ok(a), got) => assert_eq!(got.as_ref(), Ok(a), "{what}: decode is not ours"),
                                (Err(_), got) => assert_eq!(got.ok(), b.ok(), "{what}: decode is not the crate's"),
                            }
                        }
                    }
                }
                eprintln!("{name}, BC{bc}: {count:?}");
                // Every case's long-fragment valid streams decode the same with both.
                assert!(count.same >= sizes.len(), "{name}, BC{bc}: {count:?}");
                total.same += count.same;
                total.both_refuse += count.both_refuse;
                total.fallback += count.fallback;
                total.only_theirs += count.only_theirs;
            }
        }
        eprintln!("all: {total:?}");
    }

    /// BC2 (ours: unsupported) and formats out of range stay ours: an error.
    #[test]
    fn other_formats_go_to_ours() {
        let t = Tables::parse_with(BUILTIN, false).unwrap();
        let f = Fast::builtin().unwrap();
        for bc in [0, 2, 8, 255] {
            let mut out = vec![0u8; 64];
            let want = bcpack::decode(bc, &[0; 64], &mut out.clone(), &t);
            assert_eq!(decode(bc, &[0; 64], &mut out, &t, Some(&f)).map(|_| ()), want);
            assert!(want.is_err());
        }
    }

    /// A panic in the crate is caught: ours decodes the stream (or refuses
    /// it, as it would have), whatever the crate wrote before panicking.
    #[test]
    fn a_panic_in_the_crate_falls_back_to_ours() {
        let t = Tables::parse_with(BUILTIN, false).unwrap();
        let f = Fast::builtin().unwrap();
        let (stream, _) = encode::synthetic(Mode::Bc7, 9, 300, 5000, &f.0);
        let want = ours(7, &stream, 300, &t).expect("a stream ours decodes");
        let mut out = vec![0u8; want.len()];
        let got = decode_with(7, &stream, &mut out, &t, Some(|dst: &mut [u8]| -> bool {
            dst.fill(0xee);
            panic!("test: the crate panics")
        }));
        assert_eq!(got, Ok(Served::Panicked));
        assert!(out == want);
        // A stream ours refuses stays refused.
        let got = decode_with(7, &stream[..10], &mut out, &t, Some(|_: &mut [u8]| -> bool { panic!("test") }));
        assert!(got.is_err());
        // The crate decoding and refusing.
        let mut out = vec![0u8; want.len()];
        assert_eq!(decode(7, &stream, &mut out, &t, Some(&f)), Ok(Served::Fast));
        assert!(out == want);
        assert_eq!(decode(7, &stream, &mut out, &t, None), Ok(Served::Ours));
    }

    /// The values that turn the switch off (the parser `enabled` uses, not
    /// the process environment: tests run on threads side by side).
    #[test]
    fn switch_values() {
        for v in ["0", "off", "OFF", "false", "no", " 0 "] {
            assert!(!switch_on(v), "{v}");
        }
        for v in ["1", "on", "true", "yes", ""] {
            assert!(switch_on(v), "{v}");
        }
    }

    /// Decoded MB/s of both decoders on generated streams with the shipped
    /// tables, one thread:
    /// `cargo test --release -p leonida-formats --lib bcpack_fast -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench() {
        use std::hint::black_box;
        use std::time::Instant;
        let ours_t = Tables::parse_with(BUILTIN, false).unwrap();
        let fast_t = Fast::builtin().unwrap();
        let blocks = 16384;
        let (mut total_ours, mut total_fast, mut bytes) = (0f64, 0f64, 0usize);
        for (bc, mode) in MODES {
            let (stream, _) = encode::synthetic(mode, 0xbe7c + u64::from(bc), blocks, 300, &fast_t.0);
            let n = blocks * if matches!(bc, 1 | 4) { 8 } else { 16 };
            let time = |f: &mut dyn FnMut(&mut [u8])| {
                let mut out = vec![0u8; n];
                let mut best = f64::MAX;
                for _ in 0..7 {
                    let at = Instant::now();
                    for _ in 0..4 {
                        f(black_box(&mut out));
                    }
                    best = best.min(at.elapsed().as_secs_f64() / 4.0);
                }
                best
            };
            let a = time(&mut |o| bcpack::decode(bc, black_box(&stream), o, &ours_t).unwrap());
            let b = time(&mut |o| fast_bcpack::decode(bc, black_box(&stream), o, &fast_t.0).unwrap());
            eprintln!(
                "BC{bc}: ours {:.0} MB/s, fast-bcpack {:.0} MB/s (x{:.1}), {} KiB out",
                n as f64 / a / 1e6,
                n as f64 / b / 1e6,
                a / b,
                n >> 10
            );
            total_ours += a;
            total_fast += b;
            bytes += n;
        }
        eprintln!(
            "all: ours {:.0} MB/s, fast-bcpack {:.0} MB/s",
            bytes as f64 / total_ours / 1e6,
            bytes as f64 / total_fast / 1e6
        );
    }
}
