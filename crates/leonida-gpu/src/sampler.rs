//! Samplers as the host describes them, from the console's sampler
//! description (`CreateSamplerX`), which names the hardware's sampler
//! fields. (Immediate samplers in shader code come decoded with the
//! translation.)

use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;

/// The fields both forms share.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fields {
    /// Point 0, bilinear 1, anisotropic point 2, anisotropic bilinear 3.
    mag: u32,
    min: u32,
    /// None 0, point 1, linear 2.
    mip: u32,
    /// Plain 0, minimum 1, maximum 2.
    mode: u32,
    /// Host address modes.
    address: [u32; 3],
    anisotropy: u32,
    /// Host comparison function.
    compare: u32,
    min_lod: f32,
    max_lod: f32,
    bias: f32,
    border: [f32; 4],
}

impl Fields {
    fn host(&self) -> D3D12_SAMPLER_DESC {
        let linear = |f: u32| u32::from(f == 1 || f == 3);
        // Anisotropic point both ways at a ratio of 1 is point sampling on the console; the
        // host's anisotropic filter at 1 blends the neighbouring texels.
        // Adapted from a GPL-3.0-or-later port (docs/credits.md).
        let point = self.mag == 2 && self.min == 2 && self.anisotropy == 1;
        let aniso = !point && (self.mag >= 2 || self.min >= 2);
        // The console compares when the instruction says so, with the
        // sampler's function; the host needs a comparison sampler for that.
        // A sampler given a real test (less ... greater-or-equal) is one;
        // never, always and none are plain samplers.
        const LESS: u32 = 2;
        const GREATER_EQUAL: u32 = 7;
        let compares = (LESS..=GREATER_EQUAL).contains(&self.compare);
        let reduction = match self.mode {
            1 => 2,
            2 => 3,
            _ => u32::from(compares),
        };
        let filter = if aniso {
            0x55
        } else {
            linear(self.min) << 4 | linear(self.mag) << 2 | u32::from(self.mip == 2)
        };
        D3D12_SAMPLER_DESC {
            Filter: D3D12_FILTER((reduction << 7 | filter) as i32),
            AddressU: D3D12_TEXTURE_ADDRESS_MODE(self.address[0] as i32),
            AddressV: D3D12_TEXTURE_ADDRESS_MODE(self.address[1] as i32),
            AddressW: D3D12_TEXTURE_ADDRESS_MODE(self.address[2] as i32),
            MipLODBias: self.bias,
            MaxAnisotropy: if aniso {
                self.anisotropy.clamp(1, 16)
            } else {
                1
            },
            ComparisonFunc: D3D12_COMPARISON_FUNC(self.compare.max(1) as i32),
            BorderColor: self.border,
            MinLOD: self.min_lod,
            // Without a mip filter the console samples mip 0 only.
            MaxLOD: if self.mip == 0 {
                self.min_lod
            } else {
                self.max_lod
            },
        }
    }
}

/// What becomes of the level bias the title sets for its upscaler (`LEONIDA_SECONDARY_MIP_BIAS`):
/// the second bias of its sampler description, word 12.
///
/// The title keeps `log2(render / output) - 1` for its material samplers, whatever upscaler
/// answers, its own included: the levels are told by the picture's size, one finer than it, and
/// not by the smaller scene's. It hands that over as the second bias and leaves the first (word
/// 11) at 0. The console's sampler has both fields and adds both to the level it computed; the
/// host has one. Where the second is left out, materials are read for the scene's size, and once
/// scaled up they look soft. The same value makes the title stream finer levels, which nothing
/// reads then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpscalerBias {
    /// Left out (the default).
    Off,
    /// One level less, never above 0: `log2(render / output)`, the level the picture's own size
    /// calls for. What shimmers at one level finer (woven cloth, gratings, wet tar under
    /// headlights) shimmers less.
    Soft,
    /// As the title gives it.
    Title,
}

impl UpscalerBias {
    /// The word of `LEONIDA_SECONDARY_MIP_BIAS`; `None` for one it does not know.
    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "0" | "off" | "false" | "no" => Some(Self::Off),
            "soft" => Some(Self::Soft),
            "title" | "1" | "on" | "true" | "yes" => Some(Self::Title),
            _ => None,
        }
    }

    /// What is added for a second bias of `secondary`, within the console field's range (signed
    /// 1.4). Only one below 0 is the upscaler's: another is the sampler's own, taken whole unless
    /// all are left out.
    fn of(self, secondary: f32) -> f32 {
        let given = if secondary.is_finite() { secondary } else { 0.0 };
        let taken = match self {
            Self::Off => return 0.0,
            // (Ahead of the range: a third of the output's size gives log2(1/3), not -1.)
            Self::Soft if given < 0.0 => (given + 1.0).min(0.0),
            Self::Soft | Self::Title => given,
        };
        taken.clamp(-2.0, 31.0 / 16.0)
    }

    /// Whether the sampler described by `words` gets a bias of the upscaler's.
    fn given_to(self, words: &[u32; 27]) -> bool {
        let secondary = f32::from_bits(words[12]);
        self != Self::Off && secondary.is_finite() && secondary < 0.0
    }
}

/// `LEONIDA_SECONDARY_MIP_BIAS`, read and said once.
pub(crate) fn upscaler_bias() -> UpscalerBias {
    static MODE: OnceLock<UpscalerBias> = OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var("LEONIDA_SECONDARY_MIP_BIAS").unwrap_or_default();
        let mode = UpscalerBias::parse(&value).unwrap_or_else(|| {
            tracing::warn!("LEONIDA_SECONDARY_MIP_BIAS={value:?} is none of off, soft and title: off");
            UpscalerBias::Off
        });
        tracing::info!(?mode, "samplers: the level bias the title sets for its upscaler (LEONIDA_SECONDARY_MIP_BIAS)");
        mode
    })
}

/// Whether [`console`] gives the sampler of `words` the title's bias for its upscaler already, so
/// that `crate::mip_bias` does not add the same curve to it.
pub(crate) fn has_upscaler_bias(words: &[u32; 27]) -> bool {
    upscaler_bias().given_to(words)
}

/// Says each second bias the title asks for once, with the first it came with and what is made of
/// them: a change of the render size brings another.
fn say_bias(primary: f32, secondary: f32, mode: UpscalerBias) {
    const MOST: usize = 24;
    static SAID: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    if secondary == 0.0 {
        return;
    }
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if said.len() >= MOST || said.contains(&secondary.to_bits()) {
        return;
    }
    said.push(secondary.to_bits());
    drop(said);
    tracing::info!(
        primary,
        secondary,
        used = level_bias(primary, secondary, mode),
        "samplers: the title gives a second level bias"
    );
}

/// The one level bias of the host for the title's two, ahead of the shared
/// host policy; a lone first one (-0 included) as it is.
fn level_bias(primary: f32, secondary: f32, mode: UpscalerBias) -> f32 {
    let primary = if primary.is_finite() { primary } else { 0.0 };
    let secondary = mode.of(secondary);
    let sum = if secondary == 0.0 { primary } else { primary + secondary };
    sum.clamp(D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MAX)
}

/// The console's sampler description (27 words): flags, magnification,
/// minification, mip and depth filters, filter mode, three address modes,
/// minimum and maximum LOD, LOD bias, secondary bias, anisotropy, its bias
/// and threshold, comparison, border color, then tuning words.
pub(crate) fn console(words: &[u32; 27]) -> D3D12_SAMPLER_DESC {
    let mode = upscaler_bias();
    say_bias(f32::from_bits(words[11]), f32::from_bits(words[12]), mode);
    console_with(words, mode)
}

/// [`console`] with what becomes of the upscaler's bias given.
fn console_with(words: &[u32; 27], mode: UpscalerBias) -> D3D12_SAMPLER_DESC {
    let f = |i: usize| f32::from_bits(words[i]);
    Fields {
        mag: words[1],
        min: words[2],
        mip: words[3],
        mode: words[5],
        address: [words[6], words[7], words[8]],
        min_lod: f(9),
        max_lod: f(10),
        bias: level_bias(f(11), f(12), mode),
        anisotropy: words[13],
        compare: words[16],
        border: [f(17), f(18), f(19), f(20)],
    }
    .host()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODES: [UpscalerBias; 3] = [UpscalerBias::Title, UpscalerBias::Soft, UpscalerBias::Off];

    #[test]
    fn combine_bias_words_before_host_policy() {
        for (primary, secondary, title, soft, off) in [
            (0.0f32, -1.5f32, -1.5f32, -0.5f32, 0.0f32),
            (-0.25, -2.0, -2.25, -1.25, -0.25),
            (-0.0, -0.0, -0.0, -0.0, -0.0),
            (-0.0, -1.0, -1.0, -0.0, -0.0),
            // One above 0 is not the upscaler's.
            (1.0, 31.0 / 16.0, 2.9375, 2.9375, 1.0),
            (1.0, 3.0, 2.9375, 2.9375, 1.0),
            (f32::NAN, -4.0, -2.0, -2.0, 0.0),
            (0.5, f32::INFINITY, 0.5, 0.5, 0.5),
            (0.5, f32::NEG_INFINITY, 0.5, 0.5, 0.5),
            (f32::NEG_INFINITY, f32::NAN, 0.0, 0.0, 0.0),
            (15.0, 1.0, D3D12_MIP_LOD_BIAS_MAX, D3D12_MIP_LOD_BIAS_MAX, 15.0),
            (-15.0, -2.0, D3D12_MIP_LOD_BIAS_MIN, D3D12_MIP_LOD_BIAS_MIN, -15.0),
            (f32::MAX, 0.0, D3D12_MIP_LOD_BIAS_MAX, D3D12_MIP_LOD_BIAS_MAX, D3D12_MIP_LOD_BIAS_MAX),
        ] {
            let mut words = [0; 27];
            (words[11], words[12]) = (primary.to_bits(), secondary.to_bits());
            for (mode, expected) in MODES.into_iter().zip([title, soft, off]) {
                let bias = console_with(&words, mode).MipLODBias;
                assert_eq!(bias.to_bits(), expected.to_bits(), "{mode:?} of {primary} and {secondary}: {bias}");
            }
        }
    }

    /// At each quality of an upscaler, from the second bias the title has there.
    #[test]
    fn the_bias_follows_the_render_size() {
        for (scale, title, soft) in [
            (1.0f32, -1.0f32, 0.0f32),
            (2.0 / 3.0, -1.585, -0.585),
            (0.58, -1.786, -0.786),
            (0.5, -2.0, -1.0),
            // (The console's field ends at -2.)
            (1.0 / 3.0, -2.0, -1.585),
        ] {
            let given = scale.log2() - 1.0;
            for (mode, expected) in MODES.into_iter().zip([title, soft, 0.0]) {
                let bias = level_bias(0.0, given, mode);
                assert!((bias - expected).abs() < 1e-3, "{mode:?} at {scale}: {bias}");
            }
        }
    }

    #[test]
    fn the_switch_takes_its_words_and_those_it_had() {
        for (words, mode) in [
            (&["title", "1", "on", "true", "yes", " Title ", "1 "][..], Some(UpscalerBias::Title)),
            (&["soft", "SOFT", " soft\t"][..], Some(UpscalerBias::Soft)),
            (&["", " ", "off", "0", "false", "no", "OFF"][..], Some(UpscalerBias::Off)),
            (&["2", "-0.5", "auto", "softer"][..], None),
        ] {
            for word in words {
                assert_eq!(UpscalerBias::parse(word), mode, "{word:?}");
            }
        }
    }

    #[test]
    fn only_a_second_bias_below_zero_is_the_upscaler_s() {
        let mut words = [0; 27];
        for (secondary, is) in
            [(-1.5f32, true), (-4.0, true), (0.0, false), (-0.0, false), (0.5, false), (f32::NAN, false), (f32::NEG_INFINITY, false)]
        {
            words[12] = secondary.to_bits();
            for mode in MODES {
                assert_eq!(mode.given_to(&words), is && mode != UpscalerBias::Off, "{mode:?} {secondary}");
            }
        }
    }

    #[test]
    fn console_passes_title_bias_to_the_shared_policy_unchanged() {
        let mut words = [0; 27];
        words[10] = 8.0f32.to_bits();
        for filters in [[1, 1, 2], [3, 3, 2], [0, 0, 1], [1, 1, 0]] {
            words[1..=3].copy_from_slice(&filters);
            for bias in [-1.5f32, -0.0, 0.5] {
                words[11] = bias.to_bits();
                for mode in MODES {
                    assert_eq!(console_with(&words, mode).MipLODBias.to_bits(), words[11]);
                }
            }
        }
    }

    /// "Anisotropic point" at a ratio of 1 samples one texel; every other anisotropic
    /// description keeps the anisotropic filter and its ratio.
    #[test]
    fn anisotropic_point_at_a_ratio_of_one_is_point_sampling() {
        let host = |mag: u32, min: u32, mip: u32, ratio: u32| {
            let mut words = [0; 27];
            words[1..=3].copy_from_slice(&[mag, min, mip]);
            words[10] = 8.0f32.to_bits();
            words[13] = ratio;
            let d = console(&words);
            (d.Filter, d.MaxAnisotropy)
        };
        assert_eq!(host(2, 2, 1, 1), (D3D12_FILTER_MIN_MAG_MIP_POINT, 1));
        assert_eq!(host(2, 2, 2, 1), (D3D12_FILTER_MIN_MAG_POINT_MIP_LINEAR, 1));
        assert_eq!(host(2, 2, 2, 4), (D3D12_FILTER_ANISOTROPIC, 4));
        for (mag, min) in [(3, 3), (3, 2), (2, 3)] {
            assert_eq!(host(mag, min, 2, 1), (D3D12_FILTER_ANISOTROPIC, 1));
        }
    }

    /// Without `LEONIDA_SECONDARY_MIP_BIAS`, the secondary bias word is left
    /// out (the default since 2.1.1, as before 2.1.0).
    #[test]
    fn console_leaves_the_secondary_bias_out_by_default() {
        if std::env::var_os("LEONIDA_SECONDARY_MIP_BIAS").is_some() {
            return;
        }
        let mut words = [0; 27];
        words[1..=3].copy_from_slice(&[1, 1, 2]);
        words[10] = 8.0f32.to_bits();
        words[11] = 0.5f32.to_bits();
        words[12] = (-1.5f32).to_bits();
        assert_eq!(console(&words).MipLODBias.to_bits(), 0.5f32.to_bits());
    }
}
