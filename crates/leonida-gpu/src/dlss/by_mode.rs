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

/// NVIDIA's choice by quality (NGX's perf-quality value): K from DLAA to Balanced, M at
/// Performance, L at Ultra Performance. Only on RTX 40 and 50 cards: M and L compute in a
/// format older cards do not have, and cost them more than the smaller scene gives.
pub(crate) fn preset_for(arch: Arch, quality: i32) -> u32 {
    match (arch, quality) {
        (Arch::Ada | Arch::Blackwell, 0) => PRESET_M,
        (Arch::Ada | Arch::Blackwell, 3) => PRESET_L,
        _ => PRESET_DEFAULT,
    }
}
