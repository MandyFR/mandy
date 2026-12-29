//! Trees between near and far (`leonida_game::hooks::Trees`): they stay until their flat stand-ins are there, at every quality
//! (`LEONIDA_TREES_STAY`).
//!
//! The title has a tree give way to its flat stand-in 1, 1, 1.5 and 2 times as far at tree quality low, medium, high and
//! ultra. Nothing moves the end of the tree itself: at high and ultra it was gone before the stand-in began, and trees
//! vanished and came back as one drove. A console never goes above medium. With all four factors 1, high and ultra keep
//! what else they give.
//!
//! The two are drawn over each other for five metres. Ten were tried: a tree one stands still before in that stretch is a
//! blur, and there were three more of them in 16 views.
//!
//! On by default; `LEONIDA_TREES_STAY=0` (or `off`) leaves the title's. Nothing is written unless what stands there is what
//! the table names.
//!
//! Adapted from GPL-3.0-or-later ports (README): the place and what is written there.

use leonida_game::hooks::Trees;
use leonida_loader::patch;

const NEAR: [f32; 4] = [1.0; 4];

fn bytes(factors: [f32; 4]) -> Vec<u8> {
    factors.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// # Safety
/// `base` is where the image the table is for is mapped, and no title code runs yet.
unsafe fn stay(table: &Trees, base: usize) -> Result<(), String> {
    // SAFETY: the caller's; the numbers are compared first.
    unsafe { patch(base + table.factors, &bytes(table.stock), &bytes(NEAR)) }
        .map_err(|e| e.to_string())
}

/// Makes the change in the image at `base` if there is a table for its build and its switch has not turned it off.
/// Call before the title runs.
pub fn install(blake3_hex: &str, base: usize) {
    let Some(table) = leonida_game::hooks::hooks(blake3_hex).and_then(|h| h.trees) else {
        return;
    };
    if !leonida_core::switch::on_by_default("LEONIDA_TREES_STAY") {
        tracing::info!("trees: as the title has them (LEONIDA_TREES_STAY=0)");
        return;
    }
    // SAFETY: the table is for this exact image (its hash), mapped at `base`; no title code runs yet.
    match unsafe { stay(&table, base) } {
        Ok(()) => tracing::info!(
            "hook: trees: they stay until their flat stand-ins are there, at every quality (LEONIDA_TREES_STAY)"
        ),
        Err(e) => tracing::warn!("trees: left as they are (LEONIDA_TREES_STAY): {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Trees {
        leonida_game::hooks::hooks(crate::hooks::RETAIL_BUILD)
            .and_then(|h| h.trees)
            .expect("the build's entry")
    }

    /// Another program's numbers stay.
    #[test]
    fn other_numbers_are_left_alone() {
        let t = Trees {
            factors: 0,
            stock: [1.0, 1.0, 1.5, 2.0],
            ..table()
        };
        for (stands, stays) in [([1.0, 1.0, 1.5, 2.0], false), ([1.0, 1.0, 1.5, 3.0], true)] {
            let image: [f32; 4] = stands;
            // SAFETY: the test's own numbers.
            assert_eq!(
                unsafe { stay(&t, &raw const image as usize) }.is_err(),
                stays
            );
            // SAFETY: as above, read anew.
            let now = unsafe { (&raw const image).read_volatile() };
            assert_eq!(now, if stays { stands } else { NEAR });
        }
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_place_is_the_one_the_table_names() {
        let t = table();
        let Some(file) = leonida_core::title_code::player_copy() else {
            return;
        };
        let factors = leonida_core::title_code::in_file(&file, t.factors, 16).expect("in the file");
        assert_eq!(factors.to_vec(), bytes(t.stock));
    }
}
