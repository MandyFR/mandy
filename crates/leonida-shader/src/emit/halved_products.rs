//! The high half of a product of two 32-bit numbers from the products of their 16-bit halves, so that a program needs no
//! 64-bit number for it: on an RTX 50, where `LEONIDA_RTX50_SHELLS` says so (`leonida-gpu` `shells.rs`).
//!
//! The result is the same for every input, to the bit ([`high`]). It is there because one program of [`PROGRAMS`] is in most
//! lists an RTX 50 stopped in, and the 64-bit product of its division is what few others like it have. That the product is
//! the cause is not known.
//!
//! What calls this file is left out of the key's sources (`option-only`, `super::amd::key_sources`): with the switch on, the
//! programs of [`PROGRAMS`] have a key of their own ([`keyed`]) and are translated again, no other is.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use super::bitcode::{Bin, Module, V};

/// The programs, by their hash.
const PROGRAMS: &[u64] = &[
    // The mesh program of a skinned model with holes cut into it. It divides by the number of its pieces: by a reciprocal,
    // made whole, and two high halves of products.
    0x6ce7_85f9_a3e6_5af2,
];

static ON: AtomicBool = AtomicBool::new(false);

/// Tells the translation whether the products of [`PROGRAMS`] are made so on this host: before anything is translated, and
/// before the translation cache's key is made.
pub fn set_halved_products(on: bool) {
    ON.store(on, Relaxed);
}

/// Whether they are ([`set_halved_products`]).
pub fn halved_products() -> bool {
    ON.load(Relaxed)
}

fn listed(hash: u64, on: bool) -> bool {
    on && PROGRAMS.contains(&hash)
}

#[cfg(test)]
thread_local! {
    /// For tests on this thread: every program.
    pub(super) static TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the program `hash` has its products made so.
fn holds(hash: u64) -> bool {
    #[cfg(test)]
    if TEST.get() {
        return true;
    }
    listed(hash, halved_products())
}

/// Whether the program emitted now has.
pub(super) fn of_this_program() -> bool {
    holds(super::by_hash::current_hash())
}

/// The high 32 bits of the product of `a` and `b`, two whole numbers of 32 bits without a sign.
///
/// With `a = a1 * 2^16 + a0` and `b = b1 * 2^16 + b0`, each half is at most `2^16 - 1`, so each product of two of them is at
/// most `2^32 - 2^17 + 1`, and with one half more added at most `2^32 - 2^16`: nothing here goes over 32 bits. `middle` is
/// `a0 * b1` and what `a0 * b0` carries, `other` is `a1 * b0` and the low half of `middle`. Then
///
/// `a * b = (a1 * b1 + middle / 2^16 + other / 2^16) * 2^32 + (other mod 2^16) * 2^16 + (a0 * b0 mod 2^16)`
///
/// (whole divisions), and what is behind the first term is below `2^32`: the bracket is the high half, for every `a` and `b`.
///
/// To check it again: `cargo test -p leonida-shader --lib of_halves` tries the same steps on the processor, with numbers of 8
/// bits for every pair there is, and with 32 bits at the edges; `--lib 64_bit_number` and `--lib products_of_halves` run what
/// is made here on Windows' software card, against the 64-bit product.
pub(super) fn high(m: &mut Module, block: usize, a: V, b: V) -> V {
    let (half, by) = (m.i32(0xFFFF), m.i32(16));
    let [[a0, a1], [b0, b1]] = [a, b].map(|v| [m.bin(block, Bin::And, v, half), m.bin(block, Bin::LShr, v, by)]);
    let low = m.bin(block, Bin::Mul, a0, b0);
    let carried = m.bin(block, Bin::LShr, low, by);
    let middle = m.bin(block, Bin::Mul, a0, b1);
    let middle = m.bin(block, Bin::Add, middle, carried);
    let kept = m.bin(block, Bin::And, middle, half);
    let other = m.bin(block, Bin::Mul, a1, b0);
    let other = m.bin(block, Bin::Add, other, kept);
    let high = m.bin(block, Bin::Mul, a1, b1);
    [middle, other].into_iter().fold(high, |high, part| {
        let part = m.bin(block, Bin::LShr, part, by);
        m.bin(block, Bin::Add, high, part)
    })
}

/// `digest` (`super::by_hash::rules_for`) of the program `hash`, made another where its products are made so: every other
/// key stays as it was.
pub(super) fn keyed(digest: [u8; 32], hash: u64) -> [u8; 32] {
    keyed_as(digest, holds(hash))
}

fn keyed_as(digest: [u8; 32], halved: bool) -> [u8; 32] {
    if !halved {
        return digest;
    }
    let mut h = blake3::Hasher::new();
    h.update(b"halved products");
    h.update(include_str!("halved_products.rs").as_bytes());
    h.update(&digest);
    *h.finalize().as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The steps of [`high`] with numbers of `bits` bits, in registers that hold no more: a carry over them ends the test.
    fn steps(bits: u32, a: u64, b: u64) -> u64 {
        let (by, half, most) = (bits / 2, (1 << (bits / 2)) - 1, (1 << bits) - 1);
        let held = |v: u64| {
            assert!(v <= most, "{a:#x} x {b:#x} goes over {bits} bits");
            v
        };
        let (a0, a1, b0, b1) = (a & half, a >> by, b & half, b >> by);
        let middle = held(held(a0 * b1) + (held(a0 * b0) >> by));
        let other = held(held(a1 * b0) + (middle & half));
        held(held(held(a1 * b1) + (middle >> by)) + (other >> by))
    }

    #[test]
    fn the_high_half_of_halves_is_right_for_every_pair_of_small_numbers_and_at_the_edges() {
        for a in 0..=0xFF {
            for b in 0..=0xFF {
                assert_eq!(steps(8, a, b), (a * b) >> 8, "{a:#x} x {b:#x}");
            }
        }
        let edges: Vec<u64> = (0..=32).flat_map(|bit| [(1 << bit) - 1, 1 << bit, (1 << bit) + 1, (1 << 32) - (1 << bit)]).filter(|&n| n < 1 << 32).collect();
        for &a in &edges {
            for &b in &edges {
                assert_eq!(steps(32, a, b), (a * b) >> 32, "{a:#x} x {b:#x}");
            }
        }
    }

    /// The key a player's translation is kept under is another where the products are made so: what was kept before is not taken.
    #[test]
    fn a_kept_translation_is_not_taken_for_the_one_of_halves() {
        // (A header alone: it parses and translates to nothing.)
        let mut made = b"DXBC".to_vec();
        made.extend([0x5A; 16]);
        [1u32, 32, 0].iter().for_each(|word| made.extend(word.to_le_bytes()));
        assert!(crate::dxbc::Container::parse(&made).is_ok());
        let key = |halved| {
            TEST.set(halved);
            let key = super::super::rules_for(&made);
            TEST.set(false);
            key
        };
        assert_eq!(key(false), key(false));
        assert_ne!(key(true), key(false));
    }

    #[test]
    fn one_program_has_its_products_halved_and_a_key_that_says_so() {
        assert_eq!(PROGRAMS, [0x6ce7_85f9_a3e6_5af2]);
        for &hash in PROGRAMS {
            assert_eq!([(hash, true), (hash, false), (hash ^ 1, true)].map(|(hash, on)| listed(hash, on)), [true, false, false]);
        }
        assert_eq!(keyed_as([7; 32], false), [7; 32]);
        assert_ne!(keyed_as([7; 32], true), [7; 32]);
    }
}
