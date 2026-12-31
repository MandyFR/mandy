//! The title's 16-bit depth textures made in 32 bits (`LEONIDA_DEPTH16_AS_32`), on Intel cards of the B series.
//!
//! On an Arc B580 the card stopped on reads of the title's arrays of 16-bit shadow maps, and not on the same maps in
//! 32-bit float. So there the host's copy of such a texture is of the 32-bit family, and what names its format follows:
//! its views, its clear value, the pipelines that draw into it, the colour texture that stands for it where shaders write
//! it. Every 16-bit depth is a 32-bit float to within a rounding, and the memory of these textures doubles.
//!
//! Two things do not follow by a change of name. A pipeline's depth bias is counted in steps of the depth format
//! ([`bias`]). And no copy goes between such a texture and one, or a buffer, with 16-bit texels: it is left out, as for the
//! colour formats that have a stand-in (`crate::list` `unlike`); the title makes none that was seen.
// Adapted: see docs/credits.md.

use std::sync::OnceLock;

/// `D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL`.
const DEPTH: u32 = 2;

/// Whether 16-bit depth is made in 32 bits on this host.
pub(crate) fn wide() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::arc::switch("LEONIDA_DEPTH16_AS_32", crate::arc::Card::second);
        if on {
            tracing::info!("depth: the title's 16-bit depth textures are 32-bit ones (LEONIDA_DEPTH16_AS_32=0: as they are)");
        }
        on
    })
}

/// The host's format for the title's `format` of a texture with these `flags`: a depth texture's alone changes.
pub(crate) fn texture(format: u32, flags: u32) -> u32 {
    if flags & DEPTH != 0 && matches!(format, 53 | 55) && wide() { texture_32(format) } else { format }
}

/// The host's format of a depth view, a clear value or a pipeline's depth for the title's `format`.
pub(crate) fn depth(format: u32) -> u32 {
    if format == 55 && wide() { 40 } else { format }
}

/// The host's format of a shader's view in `format` of a texture of the 32-bit family.
pub(crate) fn view(format: u32) -> u32 {
    if matches!(format, 54..=57) && wide() { view_32(format) } else { format }
}

/// R16_TYPELESS and D16_UNORM, in 32 bits.
fn texture_32(format: u32) -> u32 {
    match format {
        53 => 39,
        55 => 40,
        other => other,
    }
}

/// The formats a view of a 16-bit depth texture has, in 32 bits: R16_FLOAT and R16_UNORM as R32_FLOAT, D16_UNORM as
/// D32_FLOAT, R16_UINT as R32_UINT.
fn view_32(format: u32) -> u32 {
    match format {
        54 | 56 => 41,
        55 => 40,
        57 => 42,
        other => other,
    }
}

/// The depth bias of a pipeline that draws into the title's depth format `title`, `bias` as the title counts it: a step
/// of 16-bit depth is 2^-16; one of 32-bit float is 2^-24 for depths from a half to one, less nearer to 0, where what is
/// left of a bias this small is lost with it.
pub(crate) fn bias(title: u32, bias: i32) -> i32 {
    if title == 55 && bias != 0 && wide() { bias_32(bias) } else { bias }
}

fn bias_32(bias: i32) -> i32 {
    bias.saturating_mul(1 << 8)
}

#[cfg(test)]
mod device_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_16_bit_depth_texture_and_what_names_it_stay_in_one_family() {
        use crate::resource::family;
        for (title, host) in [(53, 39), (55, 40)] {
            assert_eq!(texture_32(title), host);
            assert_eq!(family(host), 39);
        }
        for title in 54..=57 {
            assert_eq!(family(view_32(title)), 39, "a view in {title}");
        }
        // Every other format, colour and depth, is as it was.
        for format in (0..=130).filter(|f| !(53..=57).contains(f)) {
            assert_eq!((texture_32(format), view_32(format)), (format, format));
        }
    }

    #[test]
    fn a_bias_moves_a_depth_as_far_in_32_bits() {
        for steps in [1, 6, -5, 400] {
            let title = f64::from(steps) * 2f64.powi(-16);
            assert_eq!(f64::from(bias_32(steps)) * 2f64.powi(-24), title);
        }
        assert_eq!(bias_32(i32::MAX), i32::MAX);
    }

    /// With no Intel card of the B series, and the switch unset, nothing changes.
    #[test]
    fn nothing_changes_on_another_card() {
        if std::env::var_os("LEONIDA_DEPTH16_AS_32").is_some() {
            return;
        }
        for format in 0..=130 {
            assert_eq!((texture(format, DEPTH), depth(format), view(format)), (format, format, format));
            assert_eq!(bias(format, 7), 7);
        }
    }
}
