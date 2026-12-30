//! The model (NGX's preset) DLSS Super Resolution works with where the player leaves
//! it to us, `auto`: by the quality and the card.
//!
//! Native has this file as it stands (`native/crates/leonida-native-pc/build.rs`), so
//! that the menu's word gives one model in both engines. `LEONIDA_DLSS_PRESET=auto` does
//! not: Native is handed the variable, does not know the word, and the menu's model counts.

use crate::mfg::Arch;

/// `NVSDK_NGX_DLSS_Hint_Render_Preset_K`: the preset requested by default (a lighter model than M).
pub(crate) const PRESET_DEFAULT: u32 = 11;
/// `.._L` and `.._M`: the models NVIDIA names for Ultra Performance and for Performance.
pub(crate) const PRESET_L: u32 = 12;
pub(crate) const PRESET_M: u32 = 13;

/// The model by quality (NGX's perf-quality value): on RTX 40 and 50 cards M wherever the scene is made larger, but L at
/// Ultra Performance, and K at the picture's own size (DLAA, 5), where M sharpens too much and costs the most. K on any
/// other card: M and L compute in a format older cards do not have, and cost them more than the smaller scene gives.
///
/// (NVIDIA names M for Performance alone. At Quality, 960 lines to 1440 on an RTX 4070 Laptop: with K a road is smeared
/// where M shows its stones, and in rain K leaves small crosses around the drops, which M does not.)
pub(crate) fn preset_for(arch: Arch, quality: i32) -> u32 {
    match (arch, quality) {
        (Arch::Ada | Arch::Blackwell, 3) => PRESET_L,
        (Arch::Ada | Arch::Blackwell, 5) => PRESET_DEFAULT,
        (Arch::Ada | Arch::Blackwell, _) => PRESET_M,
        _ => PRESET_DEFAULT,
    }
}
