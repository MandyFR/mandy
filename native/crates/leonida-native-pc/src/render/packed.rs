//! Mesh and pixel programs that pass the console's 16-bit values two to a dword, as the console does.
//!
//! In the pack each such value is a component of 32 bits of its own. NVIDIA's cards keep room for every component a mesh program declares, for as long as
//! its triangles are drawn; packed, these take half of it. `leonida-native` makes the packed forms of the mesh programs that have such values, and of
//! the pixel programs behind them, in a file beside the pack ([`FILE`], `make-pack --packed`): the pack stays as it is.
//!
//! A pair of programs is packed as a whole or not at all, when its pipeline is made (`Recipe::packed` in [`super::pipelines`]):
//! * a packed value is called by a digest of what is in it and where, so programs that do not agree on that have no value in common, and a packed
//!   form has none in common with a usual one: D3D12 makes no pipeline of them, and [`super::values`] sees it before;
//! * one of ours that runs in the place of a program ([`super::shorter`]), a mod's or a folder's takes and hands on the usual values: with one of those the pair
//!   stays usual. Some of our mesh programs are there in both forms (`shorter/packed.rs`) and are packed like the pack's;
//! * a program binds the same in both forms, byte for byte, or it has no packed one: the root signature and all that is set for it stay;
//! * what the driver refuses or crashes on is made of the usual pair, from then on.
//!
//! On with NVIDIA's cards under Windows; `LEONIDA_NATIVE_HALF_PAIRS=0` is the way back. The pipelines of the pairs are other ones and
//! are compiled once; those there were stay on the disk, and count again without it.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Beside the pack.
pub const FILE: &str = "render.packed.pack";
/// The version of these forms: one more has them made again for everybody who wants them, and leaves the pack as it is.
const VERSION: u32 = 1;

/// What the file is made for, beside a pack that is made for `pack` ([`super::beside`]): with several lanes in a thread too, or without. (Those made before
/// 2.2.8 had one lane in a thread for whoever had not set the switch; they are not made anew for that alone.)
pub fn made_for(pack: &str) -> String {
    let lanes = if super::woven::is_wanted_for(pack.split(' ').nth(1).unwrap_or_default()) { format!("-lanes{}", super::woven::tried()) } else { String::new() };
    format!("{pack} {VERSION}{lanes}")
}

const NVIDIA: u32 = 0x10de;

/// On where nothing is said.
const BY_ITSELF: bool = true;

/// The renderer's card is one of those it is for.
static FOR_IT: AtomicBool = AtomicBool::new(false);

/// Says whose card the renderer draws with, before the pack is opened.
pub(super) fn drawn_with(vendor: u32, on_wine: bool) {
    FOR_IT.store(vendor == NVIDIA && !on_wine, Relaxed);
}

/// Whether the player's words ask for it.
fn asked(value: Option<&str>) -> bool {
    match value.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => true,
        "0" | "off" | "false" | "no" => false,
        _ => BY_ITSELF,
    }
}

/// Whether the forms are wanted for programs of this `kind` ([`super::Enough::kind`]).
pub fn is_wanted_for(kind: &str) -> bool {
    is_for(kind) && !crate::panels::on_wine() && is_asked()
}

/// NVIDIA's cards, but those that are to do without barycentrics: the pixel programs of these forms weigh the halves by them.
fn is_for(kind: &str) -> bool {
    kind.starts_with("nvidia-") && !kind.contains("-without-barycentrics")
}

fn is_asked() -> bool {
    asked(std::env::var("LEONIDA_NATIVE_HALF_PAIRS").ok().as_deref())
}

pub(super) fn wanted() -> bool {
    #[cfg(test)]
    if let Some(wanted) = super::beside::TEST_WANTED.get() {
        return wanted;
    }
    FOR_IT.load(Relaxed) && is_asked() && !super::card::leaves_barycentrics_out()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_for_whoever_asks() {
        assert!(["1", " ON ", "true", "yes"].iter().all(|v| asked(Some(v))));
        assert!(!["0", "off", "False", "no"].iter().any(|v| asked(Some(v))));
        assert!([None, Some(""), Some("2")].iter().all(|v| asked(*v) == BY_ITSELF));
    }

    #[test]
    fn it_is_for_nvidias_cards_with_barycentrics() {
        assert!(is_for("nvidia-32") && is_for("nvidia-32-without-rays"));
        assert!(!is_for("nvidia-32-without-barycentrics") && !is_for("intel-32") && !is_for("amd-64-later"));
    }
}
