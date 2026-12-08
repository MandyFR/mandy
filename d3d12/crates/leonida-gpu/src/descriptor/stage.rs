//! What the title's texture events (`crate::texevents`) and the pieces of streamed buffers (`crate::pieces`) tell the
//! descriptor layer about title memory whose answer changed, and the hasher of the layer's per-list maps.
//!
//! The model keeps a table of staged views by address here and drops the entries a change or a departure meets. Ours
//! keeps no such table: a placed view's record names its shape and address by words and is made again by the next
//! texture pass of its slots ([`super::host::levels_changed`]). So [`changed`] and [`left`] tell that pass about a
//! single address (what the texture events say: the start of an object) and leave a longer range, which only buffer
//! views of pieces name, to the host copies' own lookup, which asks by address at every draw
//! (`docs/event-memory-gaps.md`).

use std::hash::Hasher;

/// The root SRV `t<SLOT_TABLES>` in the translator's root constant-buffer space (`leonida_shader::emit::ROOT_CBV_SPACE`):
/// a raw buffer of host view slots the host binds for a stage that reads a view table's descriptors, the lists of
/// the draw's tables (`crate::draw`, step 3 of the views' port).
///
/// The model numbers it 252, which is `SLOT_TABLE_STRIDES` here and is read by the translator already; changing that
/// would change the translator's output for everyone. These two are the first free numbers below our top block
/// (`SLOT_MESH_IN` 250 to `SLOT_STRIDES` 255; 242..=247 stay free): `docs/event-memory-gaps.md`. The translator's own
/// constants of them come with its change (`crates/leonida-shader/src/emit/shader.rs`), which takes these values.
#[allow(dead_code)] // read by the translator's change and the draw's binds, which come after this one
pub(crate) const SLOT_TABLES: u8 = 249;
/// The root SRV `t<SLOT_SHIFTS>` of a stage that reads a buffer through a descriptor from a table or the view heap: a
/// raw buffer of `SLOT_STRIDES_COUNT` dwords, dword `i` the bytes (0, 4, 8 or 12) by which the raw view at host view
/// heap slot `i` begins before the console's view it was made from. The model numbers it 253, which is our `SLOT_FAULTS`
/// (a root UAV; an SRV of the same number would not clash, so 248 is a choice, not forced).
#[allow(dead_code)] // as `SLOT_TABLES`
pub(crate) const SLOT_SHIFTS: u8 = 248;

/// The five words a view's record carries after its first three ([`super::Record::carried`]), made when the title makes
/// the view. Zero for now: the staged views (the next steps of the port) fill them.
pub(crate) fn carry(_view: &super::View, _i: u32, _generation: u32) -> [u32; 5] {
    [0; 5]
}

/// The host copy that answers for addresses in `[start, end)` may be another from now on, or the texture object
/// there is another: the slots that show a placed texture at `start` are made again at the next texture pass.
/// A mip handle (`crate::mips`) is no such start: its slots have no span of memory
/// ([`super::host::is_handle_slot`]), and the drain that sends the handle's texture makes again those that show it
/// (`crate::texevents::slots_showing`).
pub(crate) fn changed(start: u64, end: u64) {
    if end == start.wrapping_add(1) {
        super::host::levels_changed(start);
    }
}

/// What lay in `[start, end)` lies there no more (a registry's entries removed, a mip handle released, a piece
/// released): as [`changed`], the slots that show a placed texture at `start` are made again.
pub(crate) fn left(start: u64, end: u64) {
    changed(start, end.min(start.saturating_add(1)));
}

/// Hashes a record's two words; and the keys of the per-list maps (`crate::host::FastMap`): pointers, addresses and
/// small numbers, each word mixed once (no SipHash).
#[derive(Default)]
pub(crate) struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_u64(&mut self, x: u64) {
        let h = (self.0 ^ x ^ (x >> 32)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = h ^ (h >> 29);
    }
    fn write_usize(&mut self, x: usize) {
        self.write_u64(x as u64);
    }
    fn write_u32(&mut self, x: u32) {
        self.write_u64(u64::from(x));
    }
    fn write_u8(&mut self, x: u8) {
        self.write_u64(u64::from(x));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasher, BuildHasherDefault};

    #[test]
    fn the_two_slots_collide_with_no_root_view_of_the_translator() {
        use leonida_shader::emit::{
            SLOT_FAULTS, SLOT_MEMORY, SLOT_MESH_IN, SLOT_MESH_OUT, SLOT_STRIDES, SLOT_TLAS_BASE, SLOT_TLAS_MAX,
        };
        // (`SLOT_TABLE_STRIDES` of `emit/shader.rs`, which the translator does not export.)
        const SLOT_TABLE_STRIDES: u8 = 252;
        let taken = [SLOT_FAULTS, SLOT_MEMORY, SLOT_MESH_IN, SLOT_MESH_OUT, SLOT_STRIDES, SLOT_TABLE_STRIDES];
        for ours in [SLOT_TABLES, SLOT_SHIFTS] {
            assert!(!taken.contains(&ours), "slot {ours} is another root view's");
            assert!(!(SLOT_TLAS_BASE..=SLOT_TLAS_MAX).contains(&ours), "slot {ours} is in the acceleration structures' range");
        }
        assert_ne!(SLOT_TABLES, SLOT_SHIFTS);
    }

    #[test]
    fn keys_a_few_bytes_apart_hash_apart_and_the_same_key_the_same() {
        let h = |k: u64| BuildHasherDefault::<KeyHasher>::default().hash_one(k);
        assert_eq!(h(0x1000), h(0x1000));
        let all: std::collections::BTreeSet<u64> = (0..4096u64).map(|i| h(0x7ff0_0000_0000 + i * 16)).collect();
        assert_eq!(all.len(), 4096);
    }
}
