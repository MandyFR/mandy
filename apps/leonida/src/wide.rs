//! The output size of the run, given to the title before it runs: one of its own as it is, a wide one by changing the
//! title for it (`leonida-ultrawide`: the picture's shape and the interface over the whole width) or, when the
//! interface was asked for in the middle, by [`crate::hooks::ultrawide_output`]. One or the other, never both: they
//! change the same places. On a 16:9 screen nothing of either is made.
//!
//! `LEONIDA_ULTRAWIDE=0` leaves the first out (the two sizes of the second are then what a wide screen gets).

use anyhow::{Context, Result};
use leonida_core::switch;
use leonida_hle::settings;
use leonida_loader::LoadedImage;
use leonida_ultrawide::{Options, Way};

use crate::hooks::{RETAIL_BUILD, ui_pool_bytes_for_layout, ui_pool_for_resolution, ui_pool_patch};

/// The field of view's factor of `LEONIDA_WIDE_FOV`; none for 1, or for what is not from 0.5 to 2.
fn fov(value: Option<&str>) -> Option<f64> {
    let text = value?.trim();
    match text.parse::<f64>() {
        Ok(v) if (0.5..=2.0).contains(&v) => Some(v).filter(|v| (v - 1.0).abs() > 1e-6),
        _ => {
            tracing::warn!("LEONIDA_WIDE_FOV: {text:?} is not a number from 0.5 to 2; ignored");
            None
        }
    }
}

/// What the title is given at `res`, by the settings and the environment.
fn options(res: (u32, u32), series_s: bool) -> Options {
    let hud_scale = settings::interface_scale().and_then(|asked| {
        let held = leonida_ultrawide::hud_scale_held(res, asked);
        if held != asked {
            tracing::info!(
                "hud_scale: {:.0}% asked for, {:.0}% given at {}x{}",
                asked * 100.0,
                held * 100.0,
                res.0,
                res.1
            );
        }
        Some(held).filter(|s| (s - 1.0).abs() > 1e-6)
    });
    Options {
        res,
        fov: fov(std::env::var("LEONIDA_WIDE_FOV").ok().as_deref()),
        hud_scale,
        loading_fill: switch::word("LEONIDA_WIDE_LOADING_ART", &["fit", "fill"]) == Some("fill"),
        plane: !series_s && switch::word("LEONIDA_UW_MAP", &["plane"]).is_some(),
    }
}

/// Changes the title for `res`: everything, or nothing and the reason.
fn whole(image: &LoadedImage, hash: &str, series_s: bool, res: (u32, u32)) -> Result<(), String> {
    if hash != RETAIL_BUILD {
        return Err(
            "this version of the game is not the one its wide sizes are known for (1.0.2.1)".into(),
        );
    }
    let o = options(res, series_s);
    let ui = leonida_ultrawide::ui_size(&o);
    let pool = ui_pool_patch(series_s, ui_pool_bytes_for_layout(ui, res));
    // SAFETY: the mapped image of that build, and no title thread has started.
    let changed = unsafe {
        leonida_ultrawide::install(
            image.base(),
            image.info().size_of_image as usize,
            &o,
            vec![pool],
        )
    }?;
    leonida_menu::hud::interface_to_the_edges();
    settings::wide_ready(leonida_ultrawide::plane_supported(&o).then_some(ui));
    println!(
        "resolution     {}x{}: the game changed for it in {changed} places, its interface laid out at {}x{}",
        res.0, res.1, ui.0, ui.1
    );
    tracing::info!(options = ?o, "hook: the title changed for a {}x{} output ({changed} places)", res.0, res.1);
    Ok(())
}

/// One of the title's own sizes in the place of `res`, and why.
fn listed_instead(image: &LoadedImage, hash: &str, series_s: bool, res: (u32, u32), why: &str) {
    let (w, h) = leonida_game::settings::listed_within(res.0, res.1);
    tracing::warn!(
        "resolution: {}x{} cannot be given to the game: {why}; nothing changed for it, {w}x{h} instead",
        res.0,
        res.1
    );
    println!(
        "resolution     {}x{} not given ({why}): {w}x{h} instead",
        res.0, res.1
    );
    settings::output_settled(w, h);
    ui_pool_for_resolution(hash, image.base(), series_s, (w, h));
}

/// The interface in the middle, 16:9, on a wide output.
fn centred(
    image: &LoadedImage,
    hash: &str,
    original: &[u8],
    series_s: bool,
    res: (u32, u32),
) -> Result<()> {
    let legacy = if leonida_hle::modules::d3d12x::virtual_hud() {
        anyhow::ensure!(!series_s, "experimental virtual HUD requires Series X");
        let size = leonida_hle::modules::d3d12x::selected_virtual_size(res)
            .context("HUD dimensions exceed supported texture limits")?;
        crate::hud_virtual::install(image.base(), hash, original, res)?;
        size
    } else {
        (3840, 2160)
    };
    // SAFETY: the mapped image is live and no title thread has started.
    unsafe { crate::hooks::ultrawide_output(hash, image.base(), series_s, res, legacy)? };
    let _ = leonida_core::NATIVE_OUTPUT.set(res);
    settings::output_settled(res.0, res.1);
    println!(
        "resolution     native SDR display mode {}x{}, the interface in the middle",
        res.0, res.1
    );
    Ok(())
}

/// Gives the title's image the output size asked for. After the settings are read, before the title runs and before
/// any other hook: a few of ours take the title as it stands then.
pub fn output(image: &LoadedImage, hash: &str, original: &[u8], series_s: bool) -> Result<()> {
    let Some(res) = settings::requested_resolution() else {
        if series_s {
            leonida_hle::modules::d3d12x::set_default_present_cap(1920, 1080);
        }
        return Ok(());
    };
    match leonida_ultrawide::way(res, settings::wide_on(), settings::interface_centred()) {
        Way::Listed => ui_pool_for_resolution(hash, image.base(), series_s, res),
        Way::Centred => centred(image, hash, original, series_s, res)?,
        Way::Whole => match whole(image, hash, series_s, res) {
            Ok(()) => settings::output_settled(res.0, res.1),
            Err(why) => listed_instead(image, hash, series_s, res, &why),
        },
        Way::No => {
            let why = if settings::wide_on() {
                "too large for the game's memory"
            } else {
                "LEONIDA_ULTRAWIDE is off"
            };
            listed_instead(image, hash, series_s, res, why);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_field_of_view_takes_a_factor_and_nothing_else() {
        assert_eq!(
            (fov(None), fov(Some("1")), fov(Some("1.0 "))),
            (None, None, None)
        );
        assert_eq!(
            (fov(Some(" 1.2")), fov(Some("0.5")), fov(Some("2"))),
            (Some(1.2), Some(0.5), Some(2.0))
        );
        for not in ["", "wide", "9", "-1", "NaN"] {
            assert_eq!(fov(Some(not)), None, "{not:?}");
        }
    }

    #[test]
    fn the_back_buffers_block_holds_the_output_and_the_interface() {
        let budget =
            |res| ui_pool_bytes_for_layout(leonida_ultrawide::ui_size(&Options::new(res)), res);
        for (res, bytes) in [
            ((5120, 2160), 0x0B20_0000), // 5171x2182 UI after the pause map adjustment
            ((3840, 1600), 0x0880_0000),
            ((5160, 2160), 0x0B40_0000),
            ((3440, 1440), 0x0800_0000),
            ((5120, 1440), 0x0BC0_0000),
            ((2560, 1080), 0x06C0_0000),
            ((2560, 1600), 0x0680_0000),
        ] {
            assert_eq!(budget(res), bytes, "{res:?}");
        }
        assert_eq!(
            ui_pool_bytes_for_layout((6450, 2700), (3440, 1440)),
            0x0B60_0000
        );
        // Its place is none of those changed for the size, so both go in together.
        for series_s in [false, true] {
            let (at, old, new) = ui_pool_patch(series_s, budget((3440, 1440)));
            assert!(
                (0x247_AD45..0x247_AD4F).contains(&at) && old.len() == 5 && old[0] == new[0],
                "{at:#x}"
            );
        }
    }
}
