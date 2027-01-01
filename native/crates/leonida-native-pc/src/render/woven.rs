//! Mesh programs whose threads each take several of the console's lanes.
//!
//! NVIDIA's cards run a mesh group 32 lanes at a time. In the pack a group of 128 threads is one of 32 that go round the whole program four times, each
//! round behind the one before and its reads of memory. Some programs are quicker when a thread does four lanes (or two) side by side: their reads go
//! out together. `leonida-native` makes that form of them in a file beside the pack ([`FILE`], `make-pack --woven`): the pack stays as it is.
//!
//! Such a form runs in the place of the pack's own ([`super::pack::Pack::with_woven`]) where both bind the very same, byte for byte. It hands on the same
//! vertices and triangles, each at the same place. With 16-bit values two to a dword ([`super::packed`]) the packed forms are made this way themselves.
//! What the driver refuses or crashes on is made of the pack's own program, from then on.
//!
//! `LEONIDA_NATIVE_SHADER_LANES=1` turns it on, for NVIDIA's cards under Windows alone; `=0` is the way back. The pipelines of
//! these programs are other ones and are compiled once; those there were stay on the disk, and count again without it.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Beside the pack.
pub const FILE: &str = "render.woven.pack";
/// The version of these forms, as with [`super::packed`]'s.
const VERSION: u32 = 2;

/// What the file is made for, beside a pack that is made for `pack` ([`super::beside`]).
pub fn made_for(pack: &str) -> String {
    format!("{pack} {VERSION}{}", tried())
}

/// What was asked for to measure with (`LEONIDA_NATIVE_PACK_LANES`): files made with it are others.
pub(super) fn tried() -> String {
    std::env::var("LEONIDA_NATIVE_PACK_LANES").map_or_else(|_| String::new(), |said| format!("-{}", said.replace(char::is_whitespace, "")))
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

fn is_asked() -> bool {
    asked(std::env::var("LEONIDA_NATIVE_SHADER_LANES").ok().as_deref())
}

/// Whether the forms are wanted for programs of this `kind` ([`super::Enough::kind`]).
pub fn is_wanted_for(kind: &str) -> bool {
    kind.starts_with("nvidia-") && !crate::panels::on_wine() && is_asked()
}

pub(super) fn wanted() -> bool {
    #[cfg(test)]
    if let Some(wanted) = super::beside::TEST_WANTED.get() {
        return wanted;
    }
    FOR_IT.load(Relaxed) && is_asked()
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
}
