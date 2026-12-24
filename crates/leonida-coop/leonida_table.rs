// Leonida's part of the address table: included into `trainer.rs`. Written for Leonida.

impl RvaTable {
    /// The table built into this crate and nothing else: [`RvaTable::load`] also takes an
    /// `rvas.json` found beside the program, and one left there by another tool would send the
    /// engine to wrong addresses.
    pub fn leonida_embedded() -> Self {
        if !has_embedded_rvas() {
            return Self::default();
        }
        Self::from_merged_map("<embedded>".to_owned(), decode_embedded_rvas_map(), None, true)
    }

    /// An address of the table by its name, for those only Leonida's own parts use; 0 if it has none.
    pub fn leonida_rva(&self, name: &str) -> u64 {
        self.raw_rvas.get(&fnv1a_64(name)).copied().unwrap_or(0)
    }

    /// The same for a table of the tests' own.
    #[cfg(test)]
    pub(crate) fn leonida_set_rva(&mut self, name: &str, rva: u64) {
        self.raw_rvas.insert(fnv1a_64(name), rva);
    }

    /// Whether the running title has at the table's main-tick call the call the table says: a
    /// table for another build does not. `read` gives five bytes of the image at an offset.
    pub fn leonida_matches(&self, read: impl FnOnce(u64) -> Option<[u8; 5]>) -> bool {
        let (site, target) = (self.main_tick_callsite, self.main_tick_orig_target);
        site != 0
            && target != 0
            && read(site).is_some_and(|c| {
                let to = i64::from(i32::from_le_bytes([c[1], c[2], c[3], c[4]]));
                c[0] == 0xE8 && site as i64 + 5 + to == target as i64
            })
    }
}

#[cfg(test)]
mod leonida_table_tests {
    use super::*;

    #[test]
    fn the_table_built_in_loads_and_knows_its_build() {
        let t = RvaTable::leonida_embedded();
        assert!(t.loaded && t.main_tick_callsite != 0);
        let to = (t.main_tick_orig_target as i64 - t.main_tick_callsite as i64 - 5) as i32;
        let mut call = [0xE8, 0, 0, 0, 0];
        call[1..].copy_from_slice(&to.to_le_bytes());
        assert!(t.leonida_matches(|at| (at == t.main_tick_callsite).then_some(call)));
        call[1] ^= 1;
        assert!(!t.leonida_matches(|_| Some(call)), "a call to elsewhere is another build");
        assert!(!t.leonida_matches(|_| None));
        assert!(!RvaTable::default().leonida_matches(|_| Some([0xE8, 0, 0, 0, 0])));
    }
}

/// The point the player placed on the map, and no route or mark of a mission's; its height is 0
/// where the map does not say it.
pub(crate) fn leonida_placed_point(base: u64, rvas: &RvaTable) -> Option<[f32; 3]> {
    let mut reader = FastSafeReader::new();
    read_active_waypoint_with_reader(&mut reader, base, rvas, true, None, false, None, true)
        .map(|(pos, _)| pos)
}
