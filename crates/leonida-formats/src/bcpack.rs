//! BCPack: lossless packing of BC1-BC7 block streams, as the console's
//! DirectStorage hardware unpacks them. Decode only; BC2 is left out (no
//! title data uses it).
//!
//! A packed stream has no header. It is 12 or 16 interleaved rANS *lanes*;
//! each lane is a run of fragments (header byte, length, payload) coded with
//! one of 128 static models, and a fixed schedule decides which lane takes
//! the next input byte. The lanes' symbols form one record per block: two
//! back references (to one of the last 256 blocks, or to a per-format
//! dictionary that stands in for blocks -1 to -255) and the residuals of the
//! endpoints and indices against them. The models, the index rank tables,
//! the BC7 control codes and the dictionaries are constants of the format,
//! kept in `bcpack-tables.bin` beside this file ([`Tables::builtin`]).

use std::cell::RefCell;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error(pub &'static str);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BCPack: {}", self.0)
    }
}

impl std::error::Error for Error {}

const MODELS: usize = 128;
const BUCKETS: usize = 9;
const HISTORY: usize = 256;
const DICTIONARY: usize = 255;
/// rANS: decode while the state is above this, read while below.
const LOW: u32 = 1 << 24;
/// Input bytes per schedule round.
const ROUND_BYTES: usize = 8;

/// The tables leonida ships with (see [`Tables::parse`]).
const BUILTIN: &[u8] = include_bytes!("bcpack-tables.bin");

/// What decides this decoder's output: its source and its tables. The
/// storage module's store of decoded results is valid only for the decoder
/// that filled it, and is emptied when either changes.
pub const IDENTITY: [&[u8]; 2] = [include_bytes!("bcpack.rs"), BUILTIN];

/// Bytes of the table file (see [`Tables::parse`]).
pub const TABLES_SIZE: usize = MODELS * BUCKETS * 2
    + 256
    + 64
    + 256
    + 64
    + 64
    + 512 * 2
    + DICTIONARY * (6 + 16 + 8 + 32 + 2 + 16 + 4 + 32 + 25 + 33 + 50 + 66);

/// Endpoints and indices of BC1, BC3, BC4 and BC5: small unsigned values,
/// summed per element modulo the element's width.
#[derive(Clone, Copy, Default)]
struct Plain {
    ep: [u8; 8],
    ix: [u8; 32],
}

#[derive(Clone, Copy, Default)]
struct Bc6Ep {
    /// Endpoint 0 R G B, then endpoints 1-3, left-aligned and biased.
    e: [[u16; 3]; 4],
}

#[derive(Clone, Copy, Default)]
struct Bc6Ix {
    mode: u8,
    ix: [i16; 16],
}

#[derive(Clone, Copy, Default)]
struct Bc7Ep {
    ctrl: u16,
    /// Per subset: R0 R1 G0 G1 B0 B1 A0 A1, left-aligned.
    rows: [[u16; 8]; 3],
}

#[derive(Clone, Copy, Default)]
struct Bc7Ix {
    bits: [u8; 2],
    ix: [[i16; 16]; 2],
}

/// The format's constant tables.
pub struct Tables {
    freq: [[u32; BUCKETS]; MODELS],
    /// Each bucket's first slot; 65536 past the model's last, and one more
    /// 65536 at the end so a bucket always has a next start.
    start: [[u32; BUCKETS + 1]; MODELS],
    /// Per model, the bucket of the first slot of each 256-slot window: the
    /// search for a slot's bucket starts there and seldom moves on.
    bucket: Box<[[u8; 256]; MODELS]>,
    /// ceil(2^32 / freq): exact division for the offsets inside a bucket.
    recip: [[u64; BUCKETS]; MODELS],
    rank1: [u8; 256],
    rank3a: [u8; 64],
    rank3c: [u8; 256],
    rank4: [u8; 64],
    rank5: [u8; 64],
    ctrl7: [u16; 512],
    bc1: Vec<Plain>,
    bc3: Vec<Plain>,
    bc4: Vec<Plain>,
    bc5: Vec<Plain>,
    bc6: Vec<(Bc6Ep, Bc6Ix)>,
    bc7: Vec<(Bc7Ep, Bc7Ix)>,
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let (head, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or(Error("table file ends early"))?;
        self.0 = rest;
        Ok(*head)
    }
    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.bytes::<1>()?[0])
    }
    fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.bytes()?))
    }
}

impl Tables {
    /// The tables leonida ships with.
    pub fn builtin() -> Result<Tables, Error> {
        Tables::parse(BUILTIN)
    }

    /// Reads the table file: 128 x 9 u16 model frequencies (per bucket, the
    /// frequency of each of its symbols), the rank tables (BC1 256 B, BC3
    /// alpha 64 B and colour 256 B, BC4 64 B, BC5 64 B), 512 u16 BC7 control
    /// words, then 255 dictionary entries per format in format order: BC1
    /// 6 + 16 B, BC3 8 + 32 B, BC4 2 + 16 B, BC5 4 + 32 B, BC6H (u8 mode,
    /// 12 u16, u8 mode, 16 i16), BC7 (u16 control, 24 u16, 2 u8, 32 i16).
    /// Little-endian, no padding. Every model must tile 65536.
    pub fn parse(bytes: &[u8]) -> Result<Tables, Error> {
        Tables::parse_with(bytes, old_bc7_reading())
    }

    /// [`Tables::parse`], with the BC7 dictionary's indices read as before
    /// the fix when `old_bc7` is set (see [`old_bc7_reading`]).
    pub fn parse_with(bytes: &[u8], old_bc7: bool) -> Result<Tables, Error> {
        if bytes.len() != TABLES_SIZE {
            return Err(Error("table file has the wrong size"));
        }
        let mut r = Reader(bytes);
        let mut freq = [[0u32; BUCKETS]; MODELS];
        let mut start = [[0u32; BUCKETS + 1]; MODELS];
        let mut bucket = Box::new([[0u8; 256]; MODELS]);
        let mut recip = [[0u64; BUCKETS]; MODELS];
        for m in 0..MODELS {
            for f in &mut freq[m] {
                *f = u32::from(r.u16()?);
            }
            // Model 16 g + shape has g + 2 buckets; bucket b > 0 holds 2^(b-1) symbols.
            let used = m / 16 + 2;
            let mut at = 0u32;
            for b in 0..used {
                if freq[m][b] == 0 {
                    return Err(Error("a model has an empty bucket"));
                }
                start[m][b] = at;
                recip[m][b] = (1u64 << 32).div_ceil(u64::from(freq[m][b]));
                at += freq[m][b] << b.saturating_sub(1);
            }
            if at != 1 << 16 {
                return Err(Error("a model does not tile 65536"));
            }
            start[m][used..].fill(1 << 16);
            for (window, b) in bucket[m].iter_mut().enumerate() {
                let first = (window as u32) << 8;
                *b = start[m][1..].iter().filter(|&&s| s <= first).count() as u8;
            }
        }
        let rank1 = r.bytes()?;
        let rank3a = r.bytes()?;
        let rank3c = r.bytes()?;
        let rank4 = r.bytes()?;
        let rank5 = r.bytes()?;
        let mut ctrl7 = [0u16; 512];
        for c in &mut ctrl7 {
            *c = r.u16()?;
        }
        let mut plain = |ep: usize, ix: usize| -> Result<Vec<Plain>, Error> {
            (0..DICTIONARY)
                .map(|_| -> Result<Plain, Error> {
                    let mut p = Plain::default();
                    for v in &mut p.ep[..ep] {
                        *v = r.u8()?;
                    }
                    for v in &mut p.ix[..ix] {
                        *v = r.u8()?;
                    }
                    Ok(p)
                })
                .collect()
        };
        let bc1 = plain(6, 16)?;
        let bc3 = plain(8, 32)?;
        let bc4 = plain(2, 16)?;
        let bc5 = plain(4, 32)?;
        let bc6 = (0..DICTIONARY)
            .map(|_| -> Result<(Bc6Ep, Bc6Ix), Error> {
                // The endpoint entry's mode byte plays no part in decoding.
                let _ = r.u8()?;
                let mut ep = Bc6Ep::default();
                for v in ep.e.as_flattened_mut() {
                    *v = r.u16()?;
                }
                let mut ix = Bc6Ix {
                    mode: r.u8()?,
                    ..Default::default()
                };
                for v in &mut ix.ix {
                    *v = r.u16()? as i16;
                }
                Ok((ep, ix))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let bc7 = (0..DICTIONARY)
            .map(|_| -> Result<(Bc7Ep, Bc7Ix), Error> {
                let mut ep = Bc7Ep {
                    ctrl: r.u16()?,
                    ..Default::default()
                };
                for v in ep.rows.as_flattened_mut() {
                    *v = r.u16()?;
                }
                let mut ix = Bc7Ix {
                    bits: [r.u8()?, r.u8()?],
                    ..Default::default()
                };
                // The 32 index slots follow the widths. The first word holds
                // the widths again in all entries but the first, yet the
                // console's decoder (GDK BCPack.dll, compared byte for byte on
                // the title's streams) takes it as pixel 0's index: read the
                // old way, the stored indices land one pixel early and BC7
                // blocks built from the dictionary come out wrong. The last
                // word spills into set 1, which no entry uses (0 bits).
                if old_bc7 {
                    // The reading before the fix: skip the word, 31 indices.
                    let _ = r.u16()?;
                    for v in &mut ix.ix.as_flattened_mut()[..31] {
                        *v = r.u16()? as i16;
                    }
                } else {
                    for v in ix.ix.as_flattened_mut() {
                        *v = r.u16()? as i16;
                    }
                }
                Ok((ep, ix))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(Tables {
            freq,
            start,
            bucket,
            recip,
            rank1,
            rank3a,
            rank3c,
            rank4,
            rank5,
            ctrl7,
            bc1,
            bc3,
            bc4,
            bc5,
            bc6,
            bc7,
        })
    }
}

/// `LEONIDA_BCPACK_OLD_BC7=1`: read the BC7 dictionary's indices as before the
/// fix (skip the word after the widths, 31 indices), for an A/B. Off by
/// default: that reading differs from the console's decoder.
pub fn old_bc7_reading() -> bool {
    std::env::var_os("LEONIDA_BCPACK_OLD_BC7").is_some_and(|v| v == "1")
}

const MAX_RETAINED_RECORDS: usize = 8 << 20;

thread_local! {
    static RECORDS: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Unpacks `src` (BC number `bc`, 1 and 3-7) into `dst`, whose length gives
/// the block count. The stream carries no size: bytes after the last one the
/// lanes need are ignored, a stream that runs out is an error.
pub fn decode(bc: u8, src: &[u8], dst: &mut [u8], tables: &Tables) -> Result<(), Error> {
    decode_with(bc, src, dst, tables, simd_enabled())
}

/// `LEONIDA_BCPACK_SIMD=0` (or `off`, `false`, `no`) forces the scalar lanes;
/// otherwise the AVX2 lanes run when the processor has AVX2. Read once.
fn simd_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let off = std::env::var("LEONIDA_BCPACK_SIMD").is_ok_and(|v| switched_off(&v));
        !off && has_avx2()
    })
}

fn switched_off(v: &str) -> bool {
    ["0", "off", "false", "no"]
        .iter()
        .any(|o| v.trim().eq_ignore_ascii_case(o))
}

fn has_avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// [`decode`] with the lanes' implementation chosen by the caller: `simd`
/// asks for the AVX2 lanes and is ignored where the processor lacks AVX2.
/// Both give the same bytes and the same errors.
fn decode_with(
    bc: u8,
    src: &[u8],
    dst: &mut [u8],
    tables: &Tables,
    simd: bool,
) -> Result<(), Error> {
    let simd = simd && has_avx2();
    let block = match bc {
        1 | 4 => 8,
        3 | 5 | 6 | 7 => 16,
        _ => return Err(Error("unsupported BC format")),
    };
    if dst.is_empty() || !dst.len().is_multiple_of(block) {
        return Err(Error("destination is not a whole number of blocks"));
    }
    let blocks = dst.len() / block;
    let (widths, per): (&[u8], usize) = match bc {
        1 => (&[7, 7, 4, 5, 4, 4, 5, 4, 7, 7, 7, 7], 1),
        3 => (&[3, 3, 7, 5, 5, 5, 5, 4, 5, 4, 7, 7], 2),
        4 => (&[7, 7, 7, 7, 5, 5, 5, 5, 5, 5, 5, 5], 1),
        5 => (&[3, 3, 7, 7, 5, 5, 5, 5, 5, 5, 5, 5], 2),
        6 => (&[3, 3, 7, 7, 7, 4, 4, 4, 5, 5, 5, 7, 7, 7, 7, 4], 2),
        _ => (&[3, 3, 7, 7, 7, 7, 7, 6, 6, 4, 5, 7, 7, 7, 7, 4], 2),
    };
    let stride = widths.len() * per;
    RECORDS.with(|scratch| {
        let mut records = scratch.borrow_mut();
        records.clear();
        records.resize(blocks * stride, 0);
        let res = (|| {
            run_lanes(tables, widths, per, blocks, src, &mut records, simd)?;
            let records = records.chunks_exact(stride);
            let out = dst.chunks_exact_mut(block);
            let t = tables;
            match bc {
                1 => plain(records, out, &t.bc1, &BC1, |s| bc1_residual(t, s), bc1_pack),
                3 => plain(records, out, &t.bc3, &BC3, |s| bc3_residual(t, s), bc3_pack),
                4 => plain(records, out, &t.bc4, &BC4, |s| bc4_residual(t, s), bc4_pack),
                5 => plain(records, out, &t.bc5, &BC5, |s| bc5_residual(t, s), bc5_pack),
                6 => bc6(records, out, &t.bc6),
                _ => bc7(records, out, t),
            }
        })();
        if records.capacity() > MAX_RETAINED_RECORDS {
            records.clear();
            records.shrink_to(MAX_RETAINED_RECORDS);
        }
        res
    })
}

// Lanes.

#[derive(Clone, Copy, Default)]
struct Lane {
    /// Symbol bits - 1 at the full alphabet.
    width: u8,
    /// 0 header, 1 length (low byte), 2 length high byte, 3 payload.
    phase: u8,
    long: bool,
    reset: bool,
    model: u8,
    need: bool,
    latch: Option<u8>,
    out: Option<u8>,
    stalled: bool,
    x: u32,
    left: u32,
}

impl Lane {
    /// One step: take the latched byte (header, length or payload) and
    /// decode at most one symbol.
    fn step(&mut self, t: &Tables) -> Result<(), Error> {
        if self.phase != 3 {
            let Some(b) = self.latch.take() else {
                return Ok(());
            };
            self.need = true;
            match self.phase {
                0 => {
                    // The top two bits shrink the alphabet; width >= 3.
                    let group = self.width - (b >> 6);
                    self.model = group * 16 + (b & 15);
                    self.reset = b & 0x10 != 0;
                    self.long = b & 0x20 != 0;
                    self.left = 0;
                    self.phase = 1;
                }
                1 if self.long => {
                    self.left = b.into();
                    self.phase = 2;
                }
                1 => {
                    self.left = u32::from(b) + 1;
                    self.phase = 3;
                }
                _ => {
                    self.left = (u32::from(b) << 8 | self.left) + 257;
                    self.phase = 3;
                }
            }
            return Ok(());
        }
        let mut x = self.x;
        if x < LOW
            && let Some(b) = self.latch.take()
        {
            self.left = self.left.wrapping_sub(1);
            x = x << 8 | u32::from(b);
        }
        self.need = self.left != 0 && self.latch.is_none();
        if x > LOW {
            let freq = &t.freq[usize::from(self.model)];
            let start = &t.start[usize::from(self.model)];
            let slot = x & 0xffff;
            // The bucket: starts are ascending, and 65536 past the model's last.
            let b = bucket_of(t, self.model, slot);
            // Bucket 0 holds symbol 0, which owns slots 1 .. f[0] - 1 (slot 0
            // is never used). Bucket b > 0 holds 2^(b-1) symbols of frequency
            // f[b] from start[b] on; offset and frequency are below 2^16, where
            // the reciprocal divides exactly.
            let (sym, f, rem) = if b == 0 {
                (0, freq[0] - 1, slot.wrapping_sub(1))
            } else {
                let offset = slot - start[b];
                let q = ((u64::from(offset) * t.recip[usize::from(self.model)][b]) >> 32) as u32;
                ((1u32 << (b - 1)) + q, freq[b], offset - q * freq[b])
            };
            self.x = (x >> 16).wrapping_mul(f).wrapping_add(rem);
            self.out = Some(sym as u8);
        } else if self.left != 0 {
            // At exactly 2^24 the lane neither reads nor decodes again; only a
            // lane that has delivered its symbols may end up there.
            self.x = x;
        } else {
            // The fragment ends; a byte read in this step does not reach the carried state.
            self.phase = 0;
            self.need = self.latch.is_none();
            if self.reset {
                self.x = 0;
            }
        }
        Ok(())
    }
}

/// The bucket holding `slot` (below 65536): the last whose start is at or
/// below it. The window table gives the bucket of the window's first slot;
/// later buckets that start inside the window are stepped over.
#[inline]
fn bucket_of(t: &Tables, model: u8, slot: u32) -> usize {
    let start = &t.start[usize::from(model)];
    let mut b = usize::from(t.bucket[usize::from(model)][(slot >> 8) as usize]);
    while start[b + 1] <= slot {
        b += 1;
    }
    b
}

fn run_lanes(
    t: &Tables,
    widths: &[u8],
    per: usize,
    blocks: usize,
    src: &[u8],
    records: &mut [u8],
    simd: bool,
) -> Result<(), Error> {
    #[cfg(target_arch = "x86_64")]
    if simd {
        // SAFETY: `simd` is only true after `has_avx2` saw AVX2.
        return unsafe { avx2::lanes(t, widths, per, blocks, src, records) };
    }
    let _ = simd;
    let mut next = src.iter().copied();
    lanes(t, widths, per, blocks, |_| next.next(), records)
}

/// Decodes `per` symbols per block on every lane into `records` (one record
/// of `widths.len() * per` symbols per block), taking input from `fetch`
/// (given the lane that takes the byte) in the order of the schedule: each
/// round the lanes step in order and take at most 8 bytes between them.
// shortcut: one lane step at a time (BC1 roughly 30-60 MB/s, BC7 15-20 MB/s
// on one core); if texture streaming needs more, run the schedule only to
// split the input per lane and decode the lanes apart.
fn lanes(
    t: &Tables,
    widths: &[u8],
    per: usize,
    blocks: usize,
    mut fetch: impl FnMut(usize) -> Option<u8>,
    records: &mut [u8],
) -> Result<(), Error> {
    let mut lanes = [Lane::default(); 16];
    let lanes = &mut lanes[..widths.len()];
    for (lane, &width) in lanes.iter_mut().zip(widths) {
        lane.width = width;
        lane.need = true;
    }
    let stride = widths.len() * per;
    let full = (1u32 << widths.len()) - 1;
    let (mut pos, mut done, mut idle) = (0, 0u32, 0);
    // Where symbol `pos` of lane 0 goes; lane j's is `per * j` further on.
    let mut at = 0;
    while pos < blocks * per {
        let (mut taken, mut moved) = (0, false);
        for (j, lane) in lanes.iter_mut().enumerate() {
            let bit = 1 << j;
            let before = taken;
            if !lane.stalled {
                lane.step(t)?;
            }
            let waiting = lane.out.is_some() && done & bit != 0;
            if lane.need && !waiting && taken < ROUND_BYTES {
                // Past the end nothing arrives; in a valid stream only finished lanes ask there.
                if let Some(b) = fetch(j) {
                    lane.latch = Some(b);
                    taken += 1;
                }
            }
            lane.stalled = (lane.need && before >= ROUND_BYTES) || waiting;
            if !lane.stalled
                && let Some(sym) = lane.out.take()
            {
                records[at + j * per] = sym;
                done |= bit;
                moved = true;
            }
        }
        if done == full {
            pos += 1;
            at += if pos.is_multiple_of(per) {
                stride - per + 1
            } else {
                1
            };
            done = 0;
            moved = true;
        }
        // Nothing read and nothing delivered for a few rounds: no lane can go on.
        idle = if taken > 0 || moved { 0 } else { idle + 1 };
        if idle > 3 {
            return Err(Error("the stream ends early or is corrupt"));
        }
    }
    Ok(())
}

/// The lanes of [`lanes`], 8 at a time in AVX2 registers, with the same
/// schedule: each round every lane steps, then the lanes that want a byte
/// take one in lane order (8 at most), then the lanes that hold a symbol
/// deliver it. The step of one lane never reads another lane, so only the
/// byte hand-out is serial, and it is done on 16-bit lane masks.
#[cfg(target_arch = "x86_64")]
mod avx2 {
    use super::{Error, LOW, ROUND_BYTES, Tables};
    use std::arch::x86_64::*;

    /// One u32 per lane (16 lanes; the 12-lane formats leave 4 inert).
    #[derive(Default)]
    struct State {
        x: [u32; 16],
        left: [u32; 16],
        model: [u32; 16],
        width: [u32; 16],
        phase: [u32; 16],
        /// Masks (all ones or zero) in the next three.
        long: [u32; 16],
        reset: [u32; 16],
        latched: [u32; 16],
        latch: [u32; 16],
        out: [u32; 16],
        row: [u32; 16],
        /// Bucket starts 1 to 8 of each lane's model, one array per bucket:
        /// set when a header picks the model, so no table lookup is left on
        /// the path of a symbol.
        starts: [[u32; 16]; 8],
    }

    macro_rules! load {
        ($a:expr, $h:expr) => {
            _mm256_loadu_si256($a.as_ptr().add(8 * $h).cast())
        };
    }
    macro_rules! store {
        ($a:expr, $h:expr, $v:expr) => {
            _mm256_storeu_si256($a.as_mut_ptr().add(8 * $h).cast(), $v)
        };
    }

    /// Lane mask of the bits of `m` that belong to half `h`.
    #[target_feature(enable = "avx2")]
    fn expand(m: u32, h: usize) -> __m256i {
        let bits = _mm256_setr_epi32(1, 2, 4, 8, 16, 32, 64, 128);
        let v = _mm256_set1_epi32(((m >> (8 * h)) & 0xff) as i32);
        _mm256_cmpeq_epi32(_mm256_and_si256(v, bits), bits)
    }

    #[target_feature(enable = "avx2")]
    fn bits(v: __m256i) -> u32 {
        _mm256_movemask_ps(_mm256_castsi256_ps(v)) as u32
    }

    /// `if m { b } else { a }` per lane.
    #[target_feature(enable = "avx2")]
    fn pick(a: __m256i, b: __m256i, m: __m256i) -> __m256i {
        _mm256_blendv_epi8(a, b, m)
    }

    /// The step of `Lane::step` for the 8 lanes of half `h`; returns the
    /// lanes that need a byte afterwards and those that decoded a symbol.
    #[target_feature(enable = "avx2")]
    fn step(t: &Tables, s: &mut State, h: usize, stalled: u32, need: u32) -> (u32, u32) {
        // SAFETY: every access is inside the 16-entry arrays (h is 0 or 1).
        unsafe {
            let ones = _mm256_set1_epi32(-1);
            let zero = _mm256_setzero_si256();
            let c = |v: i32| _mm256_set1_epi32(v);
            let run = _mm256_andnot_si256(expand(stalled, h), ones);
            let phase = load!(s.phase, h);
            let ph3 = _mm256_cmpeq_epi32(phase, c(3));
            let latched = load!(s.latched, h);
            let latch = load!(s.latch, h);
            let left0 = load!(s.left, h);
            let x0 = load!(s.x, h);
            let long0 = load!(s.long, h);
            let reset0 = load!(s.reset, h);
            let model0 = load!(s.model, h);
            let need0 = expand(need, h);

            // Header, length and length-high phases: they consume the latch.
            let hdr = _mm256_and_si256(_mm256_andnot_si256(ph3, run), latched);
            let (model, reset, long, hleft, hphase) = if bits(hdr) == 0 {
                (model0, reset0, long0, left0, phase)
            } else {
                let p0 = _mm256_and_si256(hdr, _mm256_cmpeq_epi32(phase, zero));
                let p1 = _mm256_and_si256(hdr, _mm256_cmpeq_epi32(phase, c(1)));
                let p2 = _mm256_and_si256(hdr, _mm256_cmpeq_epi32(phase, c(2)));
                let p1long = _mm256_and_si256(p1, long0);
                let p1short = _mm256_andnot_si256(long0, p1);
                let group = _mm256_sub_epi32(load!(s.width, h), _mm256_srli_epi32(latch, 6));
                let new_model =
                    _mm256_or_si256(_mm256_slli_epi32(group, 4), _mm256_and_si256(latch, c(15)));
                let flag = |f: i32| _mm256_cmpeq_epi32(_mm256_and_si256(latch, c(f)), c(f));
                let model = pick(model0, new_model, p0);
                let reset = pick(reset0, flag(0x10), p0);
                let long = pick(long0, flag(0x20), p0);
                let mut hleft = zero;
                hleft = pick(hleft, latch, p1long);
                hleft = pick(hleft, _mm256_add_epi32(latch, c(1)), p1short);
                let wide = _mm256_or_si256(_mm256_slli_epi32(latch, 8), left0);
                hleft = pick(hleft, _mm256_add_epi32(wide, c(257)), p2);
                let mut hphase = pick(phase, c(1), p0);
                hphase = pick(hphase, c(2), p1long);
                hphase = pick(hphase, c(3), _mm256_or_si256(p1short, p2));
                store!(s.model, h, model);
                let mut fresh = bits(p0);
                while fresh != 0 {
                    let j = 8 * h + fresh.trailing_zeros() as usize;
                    fresh &= fresh - 1;
                    let m = (s.model[j] & 127) as usize;
                    for k in 0..8 {
                        s.starts[k][j] = t.start[m][k + 1];
                    }
                }
                (model, reset, long, hleft, hphase)
            };

            // Payload phase.
            let r3 = _mm256_and_si256(run, ph3);
            let flip = c(i32::MIN);
            let below =
                _mm256_cmpgt_epi32(c((LOW ^ 0x8000_0000) as i32), _mm256_xor_si256(x0, flip));
            let take = _mm256_and_si256(_mm256_and_si256(r3, below), latched);
            let left3 = _mm256_add_epi32(left0, take);
            let x3 = pick(x0, _mm256_or_si256(_mm256_slli_epi32(x0, 8), latch), take);
            let latched3 = _mm256_andnot_si256(take, latched);
            let left_zero = _mm256_cmpeq_epi32(left3, zero);
            let above =
                _mm256_cmpgt_epi32(_mm256_xor_si256(x3, flip), c((LOW ^ 0x8000_0000) as i32));
            let dec = _mm256_and_si256(r3, above);
            let fin = _mm256_andnot_si256(above, _mm256_and_si256(r3, left_zero));
            let cont = _mm256_andnot_si256(above, _mm256_andnot_si256(left_zero, r3));
            let no_latch3 = _mm256_andnot_si256(latched3, ones);
            let need3 = _mm256_and_si256(_mm256_andnot_si256(left_zero, ones), no_latch3);

            let mut x = pick(x0, x3, cont);
            x = pick(x, _mm256_andnot_si256(reset0, x0), fin);
            let mut out = load!(s.out, h);
            if bits(dec) != 0 {
                let slot = _mm256_and_si256(x3, c(0xffff));
                // The bucket is the number of starts (1 to 8) at or below the
                // slot; bucket 0 starts at 1 (slot 0 is never used, and its
                // offset is then `slot - 1` like the scalar path), the one
                // after the last ends at 65536.
                let (mut b, mut from) = (zero, c(1));
                let mut to = load!(s.starts[0], h);
                for k in 0..8 {
                    let start = load!(s.starts[k], h);
                    let above = _mm256_cmpgt_epi32(start, slot);
                    let after = if k < 7 {
                        load!(s.starts[k + 1], h)
                    } else {
                        c(1 << 16)
                    };
                    from = pick(start, from, above);
                    to = pick(after, to, above);
                    b = _mm256_add_epi32(b, _mm256_add_epi32(c(1), above));
                }
                let width = _mm256_sub_epi32(to, from);
                let shift = _mm256_max_epi32(_mm256_sub_epi32(b, c(1)), zero);
                let f = _mm256_srlv_epi32(width, shift);
                let offset = _mm256_sub_epi32(slot, from);
                // floor(offset / f) for offset and f below 2^16: when the
                // quotient is not an integer it is at least 1/f from one, a
                // relative gap of at least 1/offset > 2^-17, far above the
                // f32 half-ulp (2^-24), so the rounded quotient truncates
                // to the exact floor.
                let q = _mm256_cvttps_epi32(_mm256_div_ps(
                    _mm256_cvtepi32_ps(offset),
                    _mm256_cvtepi32_ps(f),
                ));
                let q = _mm256_andnot_si256(_mm256_cmpeq_epi32(b, zero), q);
                let rem = _mm256_sub_epi32(offset, _mm256_mullo_epi32(q, f));
                let sym = _mm256_add_epi32(_mm256_srli_epi32(_mm256_sllv_epi32(c(1), b), 1), q);
                let xd = _mm256_add_epi32(_mm256_mullo_epi32(_mm256_srli_epi32(x3, 16), f), rem);
                x = pick(x, xd, dec);
                out = pick(out, sym, dec);
            }

            // Merge: header lanes, payload lanes, the rest unchanged.
            let mut needv = pick(need0, ones, hdr);
            needv = pick(needv, pick(need3, no_latch3, fin), r3);
            let phase_new = pick(hphase, zero, fin);
            let left_new = pick(pick(left0, hleft, hdr), left3, r3);
            let latched_new = pick(_mm256_andnot_si256(hdr, latched), latched3, r3);
            store!(s.x, h, x);
            store!(s.left, h, left_new);
            store!(s.model, h, model);
            store!(s.phase, h, phase_new);
            store!(s.long, h, long);
            store!(s.reset, h, reset);
            store!(s.latched, h, latched_new);
            store!(s.out, h, out);
            (bits(needv), bits(dec))
        }
    }

    /// Lane masks as 8-lane halves of the row of delivered symbols.
    #[target_feature(enable = "avx2")]
    fn deliver(s: &mut State, h: usize, delivered: u32) {
        // SAFETY: as in `step`.
        unsafe {
            let row = pick(load!(s.row, h), load!(s.out, h), expand(delivered, h));
            store!(s.row, h, row);
        }
    }

    /// For lane `j` of a byte's lane mask `m`: the number of lanes below it
    /// in the mask if `j` is in it, else 0x80 (a shuffle that yields zero).
    const fn rank_table() -> [[u8; 8]; 256] {
        let mut t = [[0x80u8; 8]; 256];
        let mut m = 0;
        while m < 256 {
            let (mut rank, mut j) = (0, 0);
            while j < 8 {
                if m >> j & 1 == 1 {
                    t[m][j] = rank;
                    rank += 1;
                }
                j += 1;
            }
            m += 1;
        }
        t
    }
    static RANK: [[u8; 8]; 256] = rank_table();

    /// Hands the bytes `src[at..]` to the lanes of half `h` in `granted`, in
    /// lane order. Reads 8 bytes from `at` whatever the count.
    #[target_feature(enable = "avx2")]
    fn take(s: &mut State, h: usize, granted: u32, src: &[u8], at: usize) {
        assert!(at + 8 <= src.len());
        // SAFETY: the 8 bytes read are inside `src`; the stores are inside the arrays.
        unsafe {
            let m = (granted >> (8 * h)) as usize & 0xff;
            let raw = _mm_loadl_epi64(src.as_ptr().add(at).cast());
            let by = _mm_shuffle_epi8(raw, _mm_loadl_epi64(RANK[m].as_ptr().cast()));
            let mask = expand(granted, h);
            let latch = pick(load!(s.latch, h), _mm256_cvtepu8_epi32(by), mask);
            store!(s.latch, h, latch);
            store!(s.latched, h, _mm256_or_si256(load!(s.latched, h), mask));
        }
    }

    #[target_feature(enable = "avx2")]
    fn grant(s: &mut State, h: usize, granted: u32) {
        // SAFETY: as in `step`.
        unsafe {
            let l = _mm256_or_si256(load!(s.latched, h), expand(granted, h));
            store!(s.latched, h, l);
        }
    }

    /// [`super::lanes`] with the bytes taken from `src` in order.
    ///
    /// # Safety
    /// The processor must have AVX2.
    #[target_feature(enable = "avx2")]
    pub(super) fn lanes(
        t: &Tables,
        widths: &[u8],
        per: usize,
        blocks: usize,
        src: &[u8],
        records: &mut [u8],
    ) -> Result<(), Error> {
        let n = widths.len();
        let mut s = State {
            width: [3; 16],
            ..State::default()
        };
        for k in 0..8 {
            s.starts[k] = [t.start[0][k + 1]; 16];
        }
        for (w, &width) in s.width.iter_mut().zip(widths) {
            *w = width.into();
        }
        let stride = n * per;
        let active = (1u32 << n) - 1;
        let (mut pos, mut at, mut idle, mut spos) = (0, 0, 0, 0);
        let (mut need, mut stalled, mut holding, mut done) = (active, 0u32, 0u32, 0u32);
        while pos < blocks * per {
            let (n0, d0) = step(t, &mut s, 0, stalled, need);
            let (n1, d1) = step(t, &mut s, 1, stalled, need);
            need = (n0 | n1 << 8) & active;
            holding |= (d0 | d1 << 8) & active;
            let waiting = holding & done;
            // Lanes that want a byte take one in lane order, 8 at most.
            let mut asking = need & !waiting;
            let (taken, capped);
            if asking.count_ones() as usize <= ROUND_BYTES && src.len() - spos >= 16 {
                // Every asking lane is served: byte k goes to the k-th lane.
                taken = asking.count_ones() as usize;
                take(&mut s, 0, asking, src, spos);
                let low = (asking & 0xff).count_ones() as usize;
                take(&mut s, 1, asking, src, spos + low);
                capped = 0;
            } else {
                let cap = (src.len() - spos).min(ROUND_BYTES);
                let (mut count, mut granted, mut last) = (0, 0u32, 0);
                while count < cap && asking != 0 {
                    let j = asking.trailing_zeros() as usize;
                    asking &= asking - 1;
                    s.latch[j] = src[spos + count].into();
                    granted |= 1 << j;
                    last = j;
                    count += 1;
                }
                grant(&mut s, 0, granted);
                grant(&mut s, 1, granted);
                taken = count;
                // Lanes after the 8th byte's lane wait for the next round.
                capped = if count == ROUND_BYTES {
                    need & !((2u32 << last) - 1)
                } else {
                    0
                };
            }
            spos += taken;
            stalled = waiting | capped;
            let delivered = holding & !stalled;
            holding &= !delivered;
            done |= delivered;
            deliver(&mut s, 0, delivered);
            deliver(&mut s, 1, delivered);
            let mut moved = delivered != 0;
            if done == active {
                for j in 0..n {
                    records[at + j * per] = s.row[j] as u8;
                }
                pos += 1;
                at += if pos % per == 0 { stride - per + 1 } else { 1 };
                done = 0;
                moved = true;
            }
            idle = if taken > 0 || moved { 0 } else { idle + 1 };
            if idle > 3 {
                return Err(Error("the stream ends early or is corrupt"));
            }
        }
        Ok(())
    }
}

// Blocks.

/// The record's endpoint and index references.
fn references(s: &[u8], paired: bool) -> (usize, usize) {
    let (d, ix) = if paired {
        (interleave(s[0], s[1]), interleave(s[2], s[3]))
    } else {
        (s[0], s[1])
    };
    let delta = (d >> 1) ^ (d & 1).wrapping_neg();
    (usize::from(ix.wrapping_add(delta)), usize::from(ix))
}

/// Two 4-bit symbols, the first on the even bits.
fn interleave(a: u8, b: u8) -> u8 {
    let spread = |v: u8| (0..4).fold(0, |acc, k| acc | (v >> k & 1) << (2 * k));
    spread(a) | spread(b) << 1
}

/// Block `i`'s reference `r`: 0 none, else `r` blocks back, before the first
/// block into the dictionary. `None` when `r` reaches past the dictionary.
fn pick<'a, T>(
    i: usize,
    r: usize,
    history: &'a [T],
    dictionary: &'a [T],
    zero: &'a T,
) -> Option<&'a T> {
    match r {
        0 => Some(zero),
        r if r <= i => Some(&history[(i - r) % HISTORY]),
        r => dictionary.get(r - i - 1),
    }
}

/// Zigzag residual (0, -1, 1, -2, ...) modulo 2^bits.
fn zz(v: u8, bits: u32) -> u8 {
    let mask = ((1u32 << bits) - 1) as u8;
    ((v >> 1) ^ if v & 1 != 0 { mask } else { 0 }) & mask
}

/// Element widths of the plain formats' endpoints and indices.
struct Widths {
    ep: [u8; 8],
    ix: [u8; 32],
    paired: bool,
}

const fn widths(ep: [u8; 8], ix3: usize, ix2: usize, paired: bool) -> Widths {
    let mut ix = [0; 32];
    let mut k = 0;
    while k < ix3 + ix2 {
        ix[k] = if k < ix3 { 3 } else { 2 };
        k += 1;
    }
    Widths { ep, ix, paired }
}

const BC1: Widths = widths([5, 6, 5, 5, 6, 5, 0, 0], 0, 16, false);
const BC3: Widths = widths([5, 6, 5, 5, 6, 5, 8, 8], 16, 16, true);
const BC4: Widths = widths([8, 8, 0, 0, 0, 0, 0, 0], 16, 0, false);
const BC5: Widths = widths([8, 8, 8, 8, 0, 0, 0, 0], 32, 0, true);

fn plain<'a>(
    records: impl Iterator<Item = &'a [u8]>,
    out: impl Iterator<Item = &'a mut [u8]>,
    dictionary: &[Plain],
    w: &Widths,
    residual: impl Fn(&[u8]) -> Plain,
    pack: fn(&Plain, &mut [u8]),
) -> Result<(), Error> {
    let mut history = vec![Plain::default(); HISTORY];
    let zero = Plain::default();
    for (i, (s, block)) in records.zip(out).enumerate() {
        let (ep_ref, ix_ref) = references(s, w.paired);
        let ep_ref = &pick(i, ep_ref, &history, dictionary, &zero)
            .ok_or(Error("endpoint reference past the dictionary"))?
            .ep;
        let ix_ref = &pick(i, ix_ref, &history, dictionary, &zero)
            .ok_or(Error("index reference past the dictionary"))?
            .ix;
        let mut v = residual(s);
        for ((v, r), bits) in v.ep.iter_mut().zip(ep_ref).zip(w.ep) {
            *v = v.wrapping_add(*r) & ((1u16 << bits) - 1) as u8;
        }
        for ((v, r), bits) in v.ix.iter_mut().zip(ix_ref).zip(w.ix) {
            *v = v.wrapping_add(*r) & ((1u8 << bits) - 1);
        }
        history[i % HISTORY] = v;
        pack(&v, block);
    }
    Ok(())
}

/// 2-bit index residuals: one symbol per 2x2 quad.
fn quads(rank: &[u8; 256], s: &[u8], ix: &mut [u8]) {
    for (q, &sym) in s.iter().enumerate() {
        let v = rank[usize::from(sym)];
        let base = (q >> 1) * 8 + (q & 1) * 2;
        for (k, p) in [0, 1, 4, 5].into_iter().enumerate() {
            ix[base + p] = v >> (2 * k) & 3;
        }
    }
}

/// 3-bit index residuals: one symbol per two pixels in raster order.
fn pairs(rank: &[u8; 64], s: &[u8], ix: &mut [u8]) {
    for (k, &sym) in s.iter().enumerate() {
        let v = rank[usize::from(sym & 63)];
        ix[2 * k] = v & 7;
        ix[2 * k + 1] = v >> 4 & 7;
    }
}

fn bc1_residual(t: &Tables, s: &[u8]) -> Plain {
    let mut v = Plain::default();
    for (k, bits) in [5, 6, 5, 5, 6, 5].into_iter().enumerate() {
        v.ep[k] = zz(s[2 + k], bits);
    }
    quads(&t.rank1, &s[8..12], &mut v.ix);
    v
}

fn bc3_residual(t: &Tables, s: &[u8]) -> Plain {
    // Colour lanes carry each channel's two endpoints together.
    let mut v = Plain {
        ep: [
            zz(s[14], 5),
            zz(s[16], 6),
            zz(s[18], 5),
            zz(s[15], 5),
            zz(s[17], 6),
            zz(s[19], 5),
            zz(s[4], 8),
            zz(s[5], 8),
        ],
        ..Default::default()
    };
    pairs(&t.rank3a, &s[6..14], &mut v.ix[..16]);
    quads(&t.rank3c, &s[20..24], &mut v.ix[16..]);
    v
}

fn bc4_residual(t: &Tables, s: &[u8]) -> Plain {
    let mut v = Plain::default();
    v.ep[..2].copy_from_slice(&[zz(s[2], 8), zz(s[3], 8)]);
    pairs(&t.rank4, &s[4..12], &mut v.ix[..16]);
    v
}

fn bc5_residual(t: &Tables, s: &[u8]) -> Plain {
    let mut v = Plain::default();
    for k in 0..4 {
        v.ep[k] = zz(s[4 + k], 8);
    }
    pairs(&t.rank5, &s[8..24], &mut v.ix);
    v
}

/// Indices along the endpoint line -> BC1 and BC4 codes.
const BC1_CODE: [u32; 4] = [0, 2, 3, 1];
const BC4_CODE: [u64; 8] = [0, 2, 3, 4, 5, 6, 7, 1];

fn bc1_color(ep: &[u8], ix: &[u8], out: &mut [u8]) {
    let c0 = u16::from(ep[0]) << 11 | u16::from(ep[1]) << 5 | u16::from(ep[2]);
    let c1 = u16::from(ep[3]) << 11 | u16::from(ep[4]) << 5 | u16::from(ep[5]);
    let bits = (0..16).fold(0, |acc, p| {
        acc | BC1_CODE[usize::from(ix[p] & 3)] << (2 * p)
    });
    out[..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    out[4..8].copy_from_slice(&bits.to_le_bytes());
}

/// BC4 half: endpoints are kept 128 below their stored value.
fn bc4_alpha(e0: u8, e1: u8, ix: &[u8], out: &mut [u8]) {
    let bits = (0..16).fold(0u64, |acc, p| {
        acc | BC4_CODE[usize::from(ix[p] & 7)] << (16 + 3 * p)
    });
    let v = u64::from(e0 ^ 0x80) | u64::from(e1 ^ 0x80) << 8 | bits;
    out[..8].copy_from_slice(&v.to_le_bytes());
}

fn bc1_pack(v: &Plain, out: &mut [u8]) {
    bc1_color(&v.ep, &v.ix, out);
}

fn bc3_pack(v: &Plain, out: &mut [u8]) {
    bc4_alpha(v.ep[6], v.ep[7], &v.ix[..16], &mut out[..8]);
    bc1_color(&v.ep, &v.ix[16..], &mut out[8..]);
}

fn bc4_pack(v: &Plain, out: &mut [u8]) {
    bc4_alpha(v.ep[0], v.ep[1], &v.ix, out);
}

fn bc5_pack(v: &Plain, out: &mut [u8]) {
    bc4_alpha(v.ep[0], v.ep[1], &v.ix[..16], &mut out[..8]);
    bc4_alpha(v.ep[2], v.ep[3], &v.ix[16..], &mut out[8..]);
}

/// A byte's even and odd bits as two zigzag-coded 4-bit residuals.
fn nibbles(b: u8, odd_first: bool) -> [i16; 2] {
    let half = |v: u8| (0..4).fold(0u8, |acc, k| acc | (v >> (2 * k) & 1) << k);
    let z = |u: u8| i16::from(u >> 1) ^ -i16::from(u & 1);
    let (even, odd) = (z(half(b)), z(half(b >> 1)));
    if odd_first { [odd, even] } else { [even, odd] }
}

/// Index residual plus reference, both left-aligned to 16 bits at their own
/// widths, back to `bits` bits (signed).
fn add_index(cur: i16, bits: u8, refv: i16, ref_bits: u8) -> i16 {
    let up = |v: i16, b: u8| {
        if b == 0 || b > 16 {
            0
        } else {
            (v as u16) << (16 - b)
        }
    };
    let sum = up(cur, bits).wrapping_add(up(refv, ref_bits)) as i16;
    if bits == 0 { 0 } else { sum >> (16 - bits) }
}

/// Little-endian bit writer for one 128-bit block.
#[derive(Default)]
struct Bits {
    v: u128,
    at: u32,
}

impl Bits {
    fn put(&mut self, value: u64, n: u32) {
        if n > 0 && self.at < 128 {
            self.v |= (u128::from(value) & ((1u128 << n) - 1)) << self.at;
        }
        self.at += n;
    }
}

// BC7.

/// Public BC7 anchor indices: second subset of two; second and third of three.
const ANCHOR2: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8,
    2, 2, 8, 8, 2, 2, 15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2,
    2, 15, 15, 15, 15, 15, 2, 2, 15,
];
const ANCHOR3A: [u8; 64] = [
    3, 3, 15, 15, 8, 3, 15, 15, 8, 8, 6, 6, 6, 5, 3, 3, 3, 3, 8, 15, 3, 3, 6, 10, 5, 8, 8, 6, 8, 5,
    15, 15, 8, 15, 3, 5, 6, 10, 8, 15, 15, 3, 15, 5, 15, 15, 15, 15, 3, 15, 5, 5, 5, 8, 5, 10, 5,
    10, 8, 13, 15, 12, 3, 3,
];
const ANCHOR3B: [u8; 64] = [
    15, 8, 8, 3, 15, 15, 3, 8, 15, 15, 15, 15, 15, 15, 15, 8, 15, 8, 15, 3, 15, 8, 15, 8, 3, 15, 6,
    10, 15, 15, 10, 8, 15, 3, 15, 10, 10, 8, 9, 10, 6, 15, 8, 15, 3, 6, 6, 8, 15, 3, 15, 15, 15,
    15, 15, 15, 15, 15, 15, 15, 3, 15, 15, 8,
];

/// Endpoint bits of R G B A per mode (public), before p-bits and rotation.
const BC7_BITS: [[u8; 4]; 8] = [
    [4, 4, 4, 0],
    [6, 6, 6, 0],
    [5, 5, 5, 0],
    [7, 7, 7, 0],
    [5, 5, 5, 6],
    [7, 7, 7, 8],
    [7, 7, 7, 7],
    [5, 5, 5, 5],
];
/// Index bits of the primary and secondary sets per mode.
const BC7_INDEX: [[u8; 2]; 8] = [
    [3, 0],
    [3, 0],
    [2, 0],
    [2, 0],
    [3, 2],
    [2, 2],
    [4, 0],
    [2, 0],
];

fn pbits(mode: u16) -> bool {
    matches!(mode, 0 | 1 | 3 | 6 | 7)
}

/// Channel precisions: the p-bit is red's lowest bit; rotation swaps alpha
/// with the rotated channel.
fn bc7_precision(ctrl: u16) -> [u8; 4] {
    let (mode, rot) = (ctrl & 7, usize::from(ctrl >> 3 & 3));
    let mut p = BC7_BITS[usize::from(mode)];
    if rot != 0 {
        p.swap(3, rot - 1);
    } else if pbits(mode) {
        p[0] += 1;
    }
    p
}

fn bc7<'a>(
    records: impl Iterator<Item = &'a [u8]>,
    out: impl Iterator<Item = &'a mut [u8]>,
    t: &Tables,
) -> Result<(), Error> {
    let mut history = vec![(Bc7Ep::default(), Bc7Ix::default()); HISTORY];
    let zero = (Bc7Ep::default(), Bc7Ix::default());
    for (i, (s, block)) in records.zip(out).enumerate() {
        let (ep_ref, ix_ref) = references(s, true);
        let ctrl = t.ctrl7[usize::from(s[31] & 15) << 5 | usize::from(s[30] & 31)];
        if ctrl == 0 {
            return Err(Error("unused BC7 control code"));
        }
        let mode = usize::from(ctrl & 7);
        let subsets = usize::from((ctrl & 0xff) >> 6);
        let prec = bc7_precision(ctrl);
        let three = subsets == 3;
        let or0 = |v: u8| if three { 0 } else { v };
        let if3 = |v: u8| if three { v } else { 0 };
        let stored = [
            [s[4], s[5], s[6], s[7], s[8], s[9], or0(s[10]), or0(s[11])],
            [
                s[12],
                s[13],
                s[14],
                s[15],
                s[16],
                s[17],
                or0(s[18]),
                or0(s[19]),
            ],
            [
                s[20],
                s[21],
                if3(s[10]),
                if3(s[11]),
                if3(s[18]),
                if3(s[19]),
                0,
                0,
            ],
        ];
        let r = &pick(i, ep_ref, &history, &t.bc7, &zero)
            .ok_or(Error("endpoint reference past the dictionary"))?
            .0;
        let mut ep = Bc7Ep {
            ctrl,
            ..Default::default()
        };
        // Rows the reference lacks build on its first row.
        let common = subsets.min(usize::from((r.ctrl & 0xff) >> 6));
        let columns = if prec[3] > 0 { 8 } else { 6 };
        for c in 0..columns {
            let p = prec[c / 2];
            if p == 0 {
                continue;
            }
            let mask = 0xffffu16 << (16 - p);
            for (row, st) in stored.iter().enumerate().take(subsets) {
                let v = st[c];
                let residual =
                    (u16::from(v >> 1) ^ (v & 1).wrapping_neg() as i8 as u16) << (16 - p);
                let base = r.rows[if row < common { row } else { 0 }][c] & mask;
                ep.rows[row][c] = base.wrapping_add(residual);
            }
        }
        let bits = BC7_INDEX[mode];
        let rx = &pick(i, ix_ref, &history, &t.bc7, &zero)
            .ok_or(Error("index reference past the dictionary"))?
            .1;
        let mut ix = Bc7Ix {
            bits,
            ..Default::default()
        };
        for (set, offsets) in [[22, 24, 26, 28], [12, 14, 16, 20]].into_iter().enumerate() {
            if bits[set] == 0 {
                continue;
            }
            for (k, o) in offsets.into_iter().enumerate() {
                for (b, &byte) in s[o..o + 2].iter().enumerate() {
                    let pair = nibbles(byte, k < 3);
                    for (h, &v) in pair.iter().enumerate() {
                        let p = 4 * k + 2 * b + h;
                        ix.ix[set][p] = add_index(v, bits[set], rx.ix[set][p], rx.bits[set]);
                    }
                }
            }
        }
        history[i % HISTORY] = (ep, ix);
        bc7_pack(&ep, &ix, prec, block);
    }
    Ok(())
}

fn bc7_pack(ep: &Bc7Ep, ix: &Bc7Ix, prec: [u8; 4], out: &mut [u8]) {
    let ctrl = ep.ctrl;
    let mode = ctrl & 7;
    let subsets = usize::from((ctrl & 0xff) >> 6);
    let part = usize::from(ctrl >> 8 & 63);
    let rot = usize::from(ctrl >> 3 & 3);
    let mut w = Bits::default();
    w.put(1 << mode, u32::from(mode) + 1);
    match mode {
        0 => w.put(part as u64, 4),
        1 | 2 | 3 | 7 => w.put(part as u64, 6),
        4 => {
            w.put(rot as u64, 2);
            w.put(u64::from(ctrl >> 5 & 1), 1);
        }
        5 => w.put(rot as u64, 2),
        _ => {}
    }
    let ends = 2 * subsets;
    let field = |row: usize, col: usize, p: u8| u64::from(ep.rows[row][col] >> (16 - p));
    let mut order = [0, 1, 2, 3];
    if rot != 0 {
        order.swap(3, rot - 1);
    }
    for ch in order {
        let p = prec[ch];
        if p == 0 {
            continue;
        }
        let drop = u32::from(ch == 0 && pbits(mode));
        for e in 0..ends {
            w.put(field(e / 2, 2 * ch + e % 2, p) >> drop, u32::from(p) - drop);
        }
    }
    match mode {
        1 => (0..subsets).for_each(|row| w.put(field(row, 0, prec[0]) & 1, 1)),
        m if pbits(m) => (0..ends).for_each(|e| w.put(field(e / 2, e % 2, prec[0]) & 1, 1)),
        _ => {}
    }
    let anchors: &[u8] = match subsets {
        2 => &[0, ANCHOR2[part]],
        3 => &[0, ANCHOR3A[part], ANCHOR3B[part]],
        _ => &[0],
    };
    let mut indices = |set: usize| {
        let bits = ix.bits[set];
        for (p, &v) in ix.ix[set].iter().enumerate() {
            let n = u32::from(bits) - u32::from(anchors.contains(&(p as u8)));
            w.put(u64::from(v as u16), n);
        }
    };
    match mode {
        4 => {
            indices(1);
            indices(0);
        }
        5 => {
            indices(0);
            indices(1);
        }
        _ => indices(0),
    }
    out.copy_from_slice(&w.v.to_le_bytes());
}

// BC6H.

/// Bits of endpoint 0, then of the other endpoints' R, G, B, per mode 1-14.
const BC6_BITS: [[u8; 4]; 15] = [
    [0; 4],
    [10, 5, 5, 5],
    [7, 6, 6, 6],
    [11, 5, 4, 4],
    [11, 4, 5, 4],
    [11, 4, 4, 5],
    [9, 5, 5, 5],
    [8, 6, 5, 5],
    [8, 5, 6, 5],
    [8, 5, 5, 6],
    [6, 6, 6, 6],
    [10, 10, 10, 10],
    [11, 9, 9, 9],
    [12, 8, 8, 8],
    [16, 4, 4, 4],
];
/// Mode code and its width, modes 1-14.
const BC6_CODE: [(u64, u32); 15] = [
    (0, 0),
    (0, 2),
    (1, 2),
    (2, 5),
    (6, 5),
    (10, 5),
    (14, 5),
    (18, 5),
    (22, 5),
    (26, 5),
    (30, 5),
    (3, 5),
    (7, 5),
    (11, 5),
    (15, 5),
];

/// A run of the public BC6H layout: `len` bits of channel `ch` (0-2; 3 is
/// the partition) of endpoint `ep`, from bit `first` up.
#[derive(Clone, Copy)]
struct Run {
    ch: u8,
    ep: u8,
    first: u8,
    len: u8,
}

const fn r(ch: u8, ep: u8, first: u8, len: u8) -> Run {
    Run { ch, ep, first, len }
}

const R: u8 = 0;
const G: u8 = 1;
const B: u8 = 2;
const D: Run = r(3, 0, 0, 5);

/// The header after the mode bits, per mode 1-14. Modes 13 and 14 write the
/// high base bits in ascending order (what the console's packer does).
#[rustfmt::skip]
const BC6_LAYOUT: [&[Run]; 15] = [
    &[],
    &[
        r(G, 2, 4, 1), r(B, 2, 4, 1), r(B, 3, 4, 1), r(R, 0, 0, 10), r(G, 0, 0, 10), r(B, 0, 0, 10),
        r(R, 1, 0, 5), r(G, 3, 4, 1), r(G, 2, 0, 4), r(G, 1, 0, 5), r(B, 3, 0, 1), r(G, 3, 0, 4),
        r(B, 1, 0, 5), r(B, 3, 1, 1), r(B, 2, 0, 4), r(R, 2, 0, 5), r(B, 3, 2, 1), r(R, 3, 0, 5),
        r(B, 3, 3, 1), D,
    ],
    &[
        r(G, 2, 5, 1), r(G, 3, 4, 1), r(G, 3, 5, 1), r(R, 0, 0, 7), r(B, 3, 0, 1), r(B, 3, 1, 1),
        r(B, 2, 4, 1), r(G, 0, 0, 7), r(B, 2, 5, 1), r(B, 3, 2, 1), r(G, 2, 4, 1), r(B, 0, 0, 7),
        r(B, 3, 3, 1), r(B, 3, 5, 1), r(B, 3, 4, 1), r(R, 1, 0, 6), r(G, 2, 0, 4), r(G, 1, 0, 6),
        r(G, 3, 0, 4), r(B, 1, 0, 6), r(B, 2, 0, 4), r(R, 2, 0, 6), r(R, 3, 0, 6), D,
    ],
    &[
        r(R, 0, 0, 10), r(G, 0, 0, 10), r(B, 0, 0, 10), r(R, 1, 0, 5), r(R, 0, 10, 1), r(G, 2, 0, 4),
        r(G, 1, 0, 4), r(G, 0, 10, 1), r(B, 3, 0, 1), r(G, 3, 0, 4), r(B, 1, 0, 4), r(B, 0, 10, 1),
        r(B, 3, 1, 1), r(B, 2, 0, 4), r(R, 2, 0, 5), r(B, 3, 2, 1), r(R, 3, 0, 5), r(B, 3, 3, 1), D,
    ],
    &[
        r(R, 0, 0, 10), r(G, 0, 0, 10), r(B, 0, 0, 10), r(R, 1, 0, 4), r(R, 0, 10, 1), r(G, 3, 4, 1),
        r(G, 2, 0, 4), r(G, 1, 0, 5), r(G, 0, 10, 1), r(G, 3, 0, 4), r(B, 1, 0, 4), r(B, 0, 10, 1),
        r(B, 3, 1, 1), r(B, 2, 0, 4), r(R, 2, 0, 4), r(B, 3, 0, 1), r(B, 3, 2, 1), r(R, 3, 0, 4),
        r(G, 2, 4, 1), r(B, 3, 3, 1), D,
    ],
    &[
        r(R, 0, 0, 10), r(G, 0, 0, 10), r(B, 0, 0, 10), r(R, 1, 0, 4), r(R, 0, 10, 1), r(B, 2, 4, 1),
        r(G, 2, 0, 4), r(G, 1, 0, 4), r(G, 0, 10, 1), r(B, 3, 0, 1), r(G, 3, 0, 4), r(B, 1, 0, 5),
        r(B, 0, 10, 1), r(B, 2, 0, 4), r(R, 2, 0, 4), r(B, 3, 1, 1), r(B, 3, 2, 1), r(R, 3, 0, 4),
        r(B, 3, 4, 1), r(B, 3, 3, 1), D,
    ],
    &[
        r(R, 0, 0, 9), r(B, 2, 4, 1), r(G, 0, 0, 9), r(G, 2, 4, 1), r(B, 0, 0, 9), r(B, 3, 4, 1),
        r(R, 1, 0, 5), r(G, 3, 4, 1), r(G, 2, 0, 4), r(G, 1, 0, 5), r(B, 3, 0, 1), r(G, 3, 0, 4),
        r(B, 1, 0, 5), r(B, 3, 1, 1), r(B, 2, 0, 4), r(R, 2, 0, 5), r(B, 3, 2, 1), r(R, 3, 0, 5),
        r(B, 3, 3, 1), D,
    ],
    &[
        r(R, 0, 0, 8), r(G, 3, 4, 1), r(B, 2, 4, 1), r(G, 0, 0, 8), r(B, 3, 2, 1), r(G, 2, 4, 1),
        r(B, 0, 0, 8), r(B, 3, 3, 1), r(B, 3, 4, 1), r(R, 1, 0, 6), r(G, 2, 0, 4), r(G, 1, 0, 5),
        r(B, 3, 0, 1), r(G, 3, 0, 4), r(B, 1, 0, 5), r(B, 3, 1, 1), r(B, 2, 0, 4), r(R, 2, 0, 6),
        r(R, 3, 0, 6), D,
    ],
    &[
        r(R, 0, 0, 8), r(B, 3, 0, 1), r(B, 2, 4, 1), r(G, 0, 0, 8), r(G, 2, 5, 1), r(G, 2, 4, 1),
        r(B, 0, 0, 8), r(G, 3, 5, 1), r(B, 3, 4, 1), r(R, 1, 0, 5), r(G, 3, 4, 1), r(G, 2, 0, 4),
        r(G, 1, 0, 6), r(G, 3, 0, 4), r(B, 1, 0, 5), r(B, 3, 1, 1), r(B, 2, 0, 4), r(R, 2, 0, 5),
        r(B, 3, 2, 1), r(R, 3, 0, 5), r(B, 3, 3, 1), D,
    ],
    &[
        r(R, 0, 0, 8), r(B, 3, 1, 1), r(B, 2, 4, 1), r(G, 0, 0, 8), r(B, 2, 5, 1), r(G, 2, 4, 1),
        r(B, 0, 0, 8), r(B, 3, 5, 1), r(B, 3, 4, 1), r(R, 1, 0, 5), r(G, 3, 4, 1), r(G, 2, 0, 4),
        r(G, 1, 0, 5), r(B, 3, 0, 1), r(G, 3, 0, 4), r(B, 1, 0, 6), r(B, 2, 0, 4), r(R, 2, 0, 5),
        r(B, 3, 2, 1), r(R, 3, 0, 5), r(B, 3, 3, 1), D,
    ],
    &[
        r(R, 0, 0, 6), r(G, 3, 4, 1), r(B, 3, 0, 1), r(B, 3, 1, 1), r(B, 2, 4, 1), r(G, 0, 0, 6),
        r(G, 2, 5, 1), r(B, 2, 5, 1), r(B, 3, 2, 1), r(G, 2, 4, 1), r(B, 0, 0, 6), r(G, 3, 5, 1),
        r(B, 3, 3, 1), r(B, 3, 5, 1), r(B, 3, 4, 1), r(R, 1, 0, 6), r(G, 2, 0, 4), r(G, 1, 0, 6),
        r(G, 3, 0, 4), r(B, 1, 0, 6), r(B, 2, 0, 4), r(R, 2, 0, 6), r(R, 3, 0, 6), D,
    ],
    &[r(R, 0, 0, 10), r(G, 0, 0, 10), r(B, 0, 0, 10), r(R, 1, 0, 10), r(G, 1, 0, 10), r(B, 1, 0, 10)],
    &[
        r(R, 0, 0, 10), r(G, 0, 0, 10), r(B, 0, 0, 10), r(R, 1, 0, 9), r(R, 0, 10, 1), r(G, 1, 0, 9),
        r(G, 0, 10, 1), r(B, 1, 0, 9), r(B, 0, 10, 1),
    ],
    &[
        r(R, 0, 0, 10), r(G, 0, 0, 10), r(B, 0, 0, 10), r(R, 1, 0, 8), r(R, 0, 10, 2), r(G, 1, 0, 8),
        r(G, 0, 10, 2), r(B, 1, 0, 8), r(B, 0, 10, 2),
    ],
    &[
        r(R, 0, 0, 10), r(G, 0, 0, 10), r(B, 0, 0, 10), r(R, 1, 0, 4), r(R, 0, 10, 6), r(G, 1, 0, 4),
        r(G, 0, 10, 6), r(B, 1, 0, 4), r(B, 0, 10, 6),
    ],
];

fn bc6_index_bits(mode: u8) -> u8 {
    match mode {
        1..=10 => 3,
        11..=14 => 4,
        _ => 0,
    }
}

fn bc6<'a>(
    records: impl Iterator<Item = &'a [u8]>,
    out: impl Iterator<Item = &'a mut [u8]>,
    dictionary: &[(Bc6Ep, Bc6Ix)],
) -> Result<(), Error> {
    let mut history = vec![(Bc6Ep::default(), Bc6Ix::default()); HISTORY];
    let zero = (
        Bc6Ep::default(),
        Bc6Ix {
            mode: 11,
            ..Default::default()
        },
    );
    let z = |v: u16| (v >> 1) ^ (v & 1).wrapping_neg();
    let wide = |a: u8, b: u8| {
        (0..8).fold(0u16, |acc, k| {
            acc | u16::from(a >> k & 1) << (2 * k) | u16::from(b >> k & 1) << (2 * k + 1)
        })
    };
    for (i, (s, block)) in records.zip(out).enumerate() {
        let (ep_ref, ix_ref) = references(s, true);
        let mode = s[30].wrapping_add(1);
        if !(1..=14).contains(&mode) {
            return Err(Error("BC6H mode out of range"));
        }
        let two = mode < 11;
        let shift = BC6_BITS[usize::from(mode)].map(|b| 16 - u32::from(b));
        let e0 = [wide(s[4], s[5]), wide(s[6], s[7]), wide(s[8], s[9])].map(z);
        let e1 = [wide(s[10], s[11]), wide(s[12], s[13]), wide(s[14], s[15])].map(z);
        let (e2, e3) = if two {
            (
                [s[16], s[18], s[20]].map(|v| z(v.into())),
                [s[17], s[19], s[21]].map(|v| z(v.into())),
            )
        } else {
            (e0, e1)
        };
        let r = &pick(i, ep_ref, &history, dictionary, &zero)
            .ok_or(Error("endpoint reference past the dictionary"))?
            .0;
        let mut ep = Bc6Ep::default();
        // Endpoint 0 at the base precision, the others per channel; the
        // reference is cut by the mask after the sum.
        let mask = |sh: u32| 0xffffu16 << sh;
        for ((e, &r), res) in ep.e[0].iter_mut().zip(&r.e[0]).zip(e0) {
            *e = r.wrapping_add(res << shift[0]) & mask(shift[0]);
        }
        for (k, res) in [e1, e2, e3]
            .iter()
            .enumerate()
            .take(if two { 3 } else { 1 })
        {
            for c in 0..3 {
                ep.e[k + 1][c] =
                    r.e[k + 1][c].wrapping_add(res[c] << shift[1 + c]) & mask(shift[1 + c]);
            }
        }
        if !two {
            for c in 0..3 {
                ep.e[2][c] = (ep.e[0][c] >> shift[0]) << shift[1];
            }
            ep.e[3] = ep.e[1];
        }
        let rx = &pick(i, ix_ref, &history, dictionary, &zero)
            .ok_or(Error("index reference past the dictionary"))?
            .1;
        let bits = bc6_index_bits(mode);
        let mut ix = Bc6Ix {
            mode,
            ..Default::default()
        };
        for k in 0..8 {
            for (h, v) in nibbles(s[22 + k], k < 6).into_iter().enumerate() {
                let p = 2 * k + h;
                ix.ix[p] = add_index(v, bits, rx.ix[p], bc6_index_bits(rx.mode));
            }
        }
        history[i % HISTORY] = (ep, ix);
        // Fields: the working value has its top bit flipped.
        let field = |k: usize, c: usize| {
            let sh = if k == 0 { shift[0] } else { shift[1 + c] };
            u64::from((ep.e[k][c] ^ 0x8000) >> sh)
        };
        let mut w = Bits::default();
        let (code, n) = BC6_CODE[usize::from(mode)];
        w.put(code, n);
        let part = s[31] & 31;
        for run in BC6_LAYOUT[usize::from(mode)] {
            if run.ch == 3 {
                w.put(part.into(), 5);
            } else {
                w.put(
                    field(run.ep.into(), run.ch.into()) >> run.first,
                    run.len.into(),
                );
            }
        }
        let anchor = if two { ANCHOR2[usize::from(part)] } else { 0 };
        for (p, &v) in ix.ix.iter().enumerate() {
            let short = p == 0 || p == usize::from(anchor);
            let v = (v as u16).wrapping_add(1 << (bits - 1));
            w.put(v.into(), u32::from(bits) - u32::from(short));
        }
        block.copy_from_slice(&w.v.to_le_bytes());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The BC7 dictionary as the console's decoder reads it: the word after
    /// the widths is pixel 0's index (the widths again in all entries but the
    /// first), so set 1 holds only the spilled 32nd word. The old reading
    /// (`LEONIDA_BCPACK_OLD_BC7=1`) is the same words one pixel earlier.
    #[test]
    fn bc7_dictionary_indices_line_up() {
        let (new, old) = (
            Tables::parse_with(BUILTIN, false).unwrap(),
            Tables::parse_with(BUILTIN, true).unwrap(),
        );
        for (k, ((_, ix), (_, was))) in new.bc7.iter().zip(&old.bc7).enumerate() {
            assert!(ix.bits[1] != 0 || ix.ix[1][1..] == [0; 15], "entry {k}: {:?}", ix.ix);
            if k > 0 {
                let widths = i16::from(ix.bits[0]) | i16::from(ix.bits[1]) << 8;
                assert_eq!(ix.ix[0][0], widths, "entry {k}");
            }
            assert_eq!(ix.ix.as_flattened()[1..], was.ix.as_flattened()[..31], "entry {k}");
        }
    }

    /// Pins the reference contract for in-range references: `r == 0` is the
    /// zero block, `r <= i` is `history[(i - r) % HISTORY]`, and
    /// `r - i - 1 < 255` is `dictionary[r - i - 1]`. The out-of-range fix
    /// must not change any of these.
    #[test]
    fn pick_returns_same_reference_for_valid_refs() {
        let dictionary: Vec<usize> = (0..DICTIONARY).collect();
        let history: Vec<usize> = (0..HISTORY).collect();
        let zero = usize::MAX;
        for i in 0..HISTORY {
            assert_eq!(pick(i, 0, &history, &dictionary, &zero), Some(&zero));
            for r in 1..=i.min(HISTORY) {
                assert_eq!(
                    pick(i, r, &history, &dictionary, &zero),
                    Some(&history[(i - r) % HISTORY])
                );
            }
            for k in 0..DICTIONARY {
                let r = i + 1 + k;
                assert_eq!(
                    pick(i, r, &history, &dictionary, &zero),
                    Some(&dictionary[k])
                );
            }
        }
    }

    /// A reference past the 255-entry dictionary is corrupt: `pick` must
    /// return `None` (the decode loops turn it into `Err(Error)`) instead of
    /// indexing out of bounds and panicking.
    #[test]
    fn pick_rejects_reference_past_dictionary() {
        let dictionary: Vec<usize> = (0..DICTIONARY).collect();
        let history: Vec<usize> = (0..HISTORY).collect();
        let zero = usize::MAX;
        assert_eq!(pick(0, 300, &history, &dictionary, &zero), None);
        // The last in-range dictionary reference still resolves.
        assert_eq!(
            pick(0, DICTIONARY, &history, &dictionary, &zero),
            Some(&dictionary[DICTIONARY - 1])
        );
    }

    #[test]
    fn decode_reuses_thread_local_scratch() {
        let tables = Tables::parse_with(BUILTIN, false).unwrap();
        let src = [0u8; 4096];
        let mut dst = vec![0u8; 16 * 16];
        // Valid-sized empty/short calls or error recovery both exercise scratch resize/reuse cleanly.
        let _ = decode(7, &src, &mut dst, &tables);
        let cap_first = RECORDS.with(|s| s.borrow().capacity());
        assert!(cap_first >= 16 * 32);
        let _ = decode(1, &src, &mut dst[..8 * 8], &tables);
        let cap_second = RECORDS.with(|s| s.borrow().capacity());
        assert_eq!(cap_second, cap_first);
    }

    #[test]
    fn reader_past_end_is_error_not_panic() {
        let mut r = Reader(&[1, 2, 3]);
        assert_eq!(r.bytes::<2>().unwrap(), [1, 2]);
        // Only one byte left: reading two used to panic in split_at.
        assert!(r.bytes::<2>().is_err());
        // The failed read consumed nothing.
        assert_eq!(r.u8().unwrap(), 3);
        assert!(r.u8().is_err());
        assert!(r.u16().is_err());
    }

    /// Pins the size gate in `parse_with` that keeps every slice reaching
    /// the `Reader` exactly `TABLES_SIZE` long (this passed before the
    /// `Reader` became fallible too).
    #[test]
    fn parse_with_rejects_wrong_size() {
        assert!(Tables::parse_with(&BUILTIN[..BUILTIN.len() - 1], false).is_err());
        let mut oversized = BUILTIN.to_vec();
        oversized.push(0);
        assert!(Tables::parse_with(&oversized, false).is_err());
        assert!(Tables::parse_with(&[], true).is_err());
    }

    // AVX2 lanes against the scalar lanes. No game data: the streams are
    // random bytes from a fixed seed. Any byte string is a stream the lanes
    // can decode (headers pick models, payload bytes feed the rANS states), so
    // the lanes' records, their errors and the schedule are compared on
    // arbitrary input; BC1, BC3, BC4 and BC5 blocks come out valid for any
    // records, and BC6H and BC7 need valid mode and control symbols, which
    // random records rarely have, so those are compared on many one to three
    // block streams, of which some decode (the test counts them).

    fn has_avx2() -> bool {
        super::has_avx2()
    }

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn bytes(&mut self, n: usize) -> Vec<u8> {
            (0..n).map(|_| (self.next() >> 24) as u8).collect()
        }
    }

    const FORMATS: [u8; 6] = [1, 3, 4, 5, 6, 7];

    fn shape(bc: u8) -> (&'static [u8], usize) {
        match bc {
            1 => (&[7, 7, 4, 5, 4, 4, 5, 4, 7, 7, 7, 7], 1),
            3 => (&[3, 3, 7, 5, 5, 5, 5, 4, 5, 4, 7, 7], 2),
            4 => (&[7, 7, 7, 7, 5, 5, 5, 5, 5, 5, 5, 5], 1),
            5 => (&[3, 3, 7, 7, 5, 5, 5, 5, 5, 5, 5, 5], 2),
            6 => (&[3, 3, 7, 7, 7, 4, 4, 4, 5, 5, 5, 7, 7, 7, 7, 4], 2),
            _ => (&[3, 3, 7, 7, 7, 7, 7, 6, 6, 4, 5, 7, 7, 7, 7, 4], 2),
        }
    }

    /// Lanes records and result, scalar then AVX2.
    fn both_lanes(
        t: &Tables,
        bc: u8,
        blocks: usize,
        src: &[u8],
    ) -> [(Result<(), Error>, Vec<u8>); 2] {
        let (widths, per) = shape(bc);
        let run = |simd: bool| {
            let mut rec = vec![0u8; blocks * widths.len() * per];
            let r = run_lanes(t, widths, per, blocks, src, &mut rec, simd);
            (r, rec)
        };
        [run(false), run(true)]
    }

    /// Streams to try: random, short (the stream ends early), and patterns
    /// whose headers and lengths sit at the extremes.
    fn streams(rng: &mut Rng, len: usize) -> Vec<Vec<u8>> {
        let mut v = vec![rng.bytes(len), rng.bytes(len / 3), rng.bytes(len / 40 + 1)];
        for fill in [0x00u8, 0xff, 0x10, 0x30, 0x20, 0x3f, 0xc0, 0x7f, 0x80] {
            v.push(vec![fill; len]);
        }
        let mut alt = rng.bytes(len);
        for b in alt.iter_mut().step_by(2) {
            *b = if *b & 1 == 0 { 0x00 } else { 0xff };
        }
        v.push(alt);
        v.push(Vec::new());
        v
    }

    #[test]
    fn avx2_lanes_match_scalar() {
        if !has_avx2() {
            eprintln!("no AVX2 here: the AVX2 lanes are not run");
            return;
        }
        let t = Tables::builtin().unwrap();
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let (mut ok, mut err) = (0, 0);
        for bc in FORMATS {
            for blocks in [1, 2, 3, 5, 7, 16, 33, 255, 256, 257, 1000, 4099] {
                for src in streams(&mut rng, blocks * 40 + 16) {
                    let [(rs, a), (rv, b)] = both_lanes(&t, bc, blocks, &src);
                    assert_eq!(rs, rv, "bc{bc} blocks {blocks} len {}", src.len());
                    if rs.is_ok() {
                        assert!(
                            a == b,
                            "bc{bc} blocks {blocks} len {}: records differ",
                            src.len()
                        );
                        ok += 1;
                    } else {
                        err += 1;
                    }
                }
            }
        }
        eprintln!("lanes parity: {ok} streams decoded, {err} ended in the same error");
        assert!(ok > 100 && err > 20);
    }

    #[test]
    fn avx2_decode_matches_scalar() {
        if !has_avx2() {
            eprintln!("no AVX2 here: the AVX2 lanes are not run");
            return;
        }
        let t = Tables::builtin().unwrap();
        let mut rng = Rng(0x1234_5678_9abc_def1);
        let mut decoded = [0usize; 8];
        for bc in FORMATS {
            let block = if bc == 1 || bc == 4 { 8 } else { 16 };
            // Few blocks for BC6H and BC7: whole random streams of many blocks
            // almost never keep every mode and control symbol valid.
            let sizes: &[usize] = if bc >= 6 {
                &[1, 1, 1, 2, 3]
            } else {
                &[1, 2, 3, 9, 100, 257, 1500]
            };
            let rounds = if bc >= 6 { 4000 } else { 12 };
            for round in 0..rounds {
                for &blocks in sizes {
                    let src = if round % 3 == 2 {
                        rng.bytes(blocks * 3)
                    } else {
                        rng.bytes(blocks * 48 + 16)
                    };
                    let mut a = vec![0xa5u8; blocks * block];
                    let mut b = a.clone();
                    let ra = decode_with(bc, &src, &mut a, &t, false);
                    let rb = decode_with(bc, &src, &mut b, &t, true);
                    assert_eq!(ra, rb, "bc{bc} blocks {blocks} round {round}");
                    assert!(
                        a == b,
                        "bc{bc} blocks {blocks} round {round}: output differs"
                    );
                    decoded[usize::from(bc)] += usize::from(ra.is_ok());
                }
            }
        }
        eprintln!("decoded streams per format (index = BC number): {decoded:?}");
        for bc in [1, 3, 4, 5, 6, 7] {
            assert!(
                decoded[bc] > 10,
                "bc{bc}: too few streams decoded to compare"
            );
        }
    }

    /// Blocks that are not a whole number of blocks, and unsupported formats,
    /// are refused the same way by both.
    #[test]
    fn avx2_decode_refuses_like_scalar() {
        let t = Tables::builtin().unwrap();
        let src = [0u8; 64];
        for simd in [false, true] {
            assert!(decode_with(1, &src, &mut [], &t, simd).is_err());
            assert!(decode_with(1, &src, &mut [0; 9], &t, simd).is_err());
            assert!(decode_with(2, &src, &mut [0; 16], &t, simd).is_err());
        }
    }

    /// The forced-scalar path is what `LEONIDA_BCPACK_SIMD=0` selects: the
    /// same bytes as the AVX2 path on a stream that decodes.
    #[test]
    fn forced_scalar_gives_the_same_bytes() {
        let t = Tables::builtin().unwrap();
        let mut rng = Rng(77);
        let src = rng.bytes(64 * 1024);
        let mut a = vec![0u8; 8 * 1000];
        let mut b = a.clone();
        decode_with(1, &src, &mut a, &t, false).unwrap();
        decode_with(1, &src, &mut b, &t, true).unwrap();
        assert!(a == b);
        assert!(a.iter().any(|&v| v != 0));
    }

    #[test]
    fn switch_values() {
        for v in ["0", "off", "OFF", "false", "no", " 0 "] {
            assert!(switched_off(v), "{v:?}");
        }
        for v in ["1", "on", "", "2", "yes"] {
            assert!(!switched_off(v), "{v:?}");
        }
    }

    /// The AVX2 lanes divide in f32: for every slot of every model of the
    /// shipped tables the f32 quotient is the exact floor the reciprocal gives.
    /// (A non-integer quotient is at least 1/f from an integer, a relative gap
    /// of at least 1/offset > 2^-17, above the f32 half-ulp 2^-24.)
    #[test]
    fn float_quotient_matches_reciprocal() {
        let t = Tables::builtin().unwrap();
        for m in 0..MODELS {
            for slot in 0..1u32 << 16 {
                let b = bucket_of(&t, m as u8, slot);
                if b == 0 {
                    continue;
                }
                let offset = slot - t.start[m][b];
                let exact = ((u64::from(offset) * t.recip[m][b]) >> 32) as u32;
                let float = (offset as f32 / t.freq[m][b] as f32) as u32;
                assert_eq!(exact, float, "model {m} slot {slot}");
            }
        }
    }

    /// The AVX2 lanes find a slot's bucket by counting the starts 1 to 8 at
    /// or below it, and take the frequency from two starts: for every slot of
    /// every model of the shipped tables both equal the scalar path's.
    #[test]
    fn bucket_and_frequency_from_starts() {
        let t = Tables::builtin().unwrap();
        for m in 0..MODELS {
            for slot in 0..1u32 << 16 {
                let b = (1..=8).filter(|&k| t.start[m][k] <= slot).count();
                assert_eq!(b, bucket_of(&t, m as u8, slot), "model {m} slot {slot}");
                let from = if b == 0 { 1 } else { t.start[m][b] };
                let to = t.start[m][b + 1];
                let f = (to - from) >> b.saturating_sub(1);
                if b == 0 {
                    assert!(t.freq[m][0] > 0, "model {m}");
                    assert_eq!(f, t.freq[m][0] - 1, "model {m} bucket 0");
                } else {
                    assert!(t.freq[m][b] > 0, "model {m} bucket {b}");
                    assert_eq!(f, t.freq[m][b], "model {m} bucket {b}");
                }
            }
        }
    }

    /// `cargo test -p leonida-formats --release --lib bench_lanes -- --ignored --nocapture`
    /// Decodes `BCPACK_BENCH_MB` (default 4) MB of output per format from a
    /// random stream, scalar and AVX2 alternately, and prints the best of 9.
    #[test]
    #[ignore]
    fn bench_lanes() {
        let t = Tables::builtin().unwrap();
        let mut rng = Rng(42);
        let src = rng.bytes(160 << 20);
        let mb = std::env::var("BCPACK_BENCH_MB")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(4usize);
        for bc in FORMATS {
            let block = if bc == 1 || bc == 4 { 8 } else { 16 };
            let blocks = (mb << 20) / block;
            let (widths, per) = shape(bc);
            let mut rec = vec![0u8; blocks * widths.len() * per];
            let mut dst = vec![0u8; blocks * block];
            let (mut lanes, mut full) = ([f64::MAX; 2], [f64::MAX; 2]);
            for _ in 0..9 {
                for (k, simd) in [false, true].into_iter().enumerate() {
                    let t0 = std::time::Instant::now();
                    let r = run_lanes(&t, widths, per, blocks, &src, &mut rec, simd);
                    assert!(r.is_ok(), "bc{bc}: the random stream ran out");
                    lanes[k] = lanes[k].min(t0.elapsed().as_secs_f64());
                    if bc < 6 {
                        let t0 = std::time::Instant::now();
                        decode_with(bc, &src, &mut dst, &t, simd).unwrap();
                        full[k] = full[k].min(t0.elapsed().as_secs_f64());
                    }
                }
            }
            let rate = |s: f64| (blocks * block) as f64 / 1e6 / s;
            let (ls, lv) = (rate(lanes[0]), rate(lanes[1]));
            let (fs, fv) = (rate(full[0]), rate(full[1]));
            println!(
                "bc{bc}: lanes scalar {ls:.1} MB/s, AVX2 {lv:.1} MB/s (x{:.2}); full decode scalar {fs:.1}, AVX2 {fv:.1} (x{:.2})",
                lv / ls,
                fv / fs
            );
        }
    }
}
