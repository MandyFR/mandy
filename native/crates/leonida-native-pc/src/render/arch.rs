//! Which series the card is of: what is told of frame generation depends on it.
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Arch {
    /// RTX 50.
    Blackwell,
    /// RTX 40.
    Ada,
    /// RTX 20 and 30.
    AmpereTuring,
    Other,
}

static ARCH: OnceLock<Arch> = OnceLock::new();

/// By the name of one of NVIDIA's cards.
pub(super) fn of_name(name: &str) -> Arch {
    let name = name.to_ascii_uppercase();
    let has = |part: &str| name.contains(part);
    let word = |word: &str| name.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == word);
    let quadro = has("QUADRO");
    if word("ADA") || has("L40") || has("RTX 40") && !quadro {
        Arch::Ada
    } else if has("RTX 50") && !quadro || has("BLACKWELL") {
        Arch::Blackwell
    } else if ["RTX 30", "RTX 20", "RTX A", "QUADRO RTX", "TITAN RTX"].into_iter().any(has) {
        Arch::AmpereTuring
    } else {
        Arch::Other
    }
}

/// The vendor and name of this device's adapter, if DXGI can identify it.
fn adapter(device: &ID3D12Device) -> Option<(u32, String)> {
    // SAFETY: a live device, and what the factory answers for its card.
    let desc = unsafe {
        CreateDXGIFactory1::<IDXGIFactory4>().and_then(|factory| factory.EnumAdapterByLuid::<IDXGIAdapter1>(device.GetAdapterLuid())).and_then(|card| card.GetDesc1())
    };
    let desc = desc.ok()?;
    let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
    Some((desc.VendorId, String::from_utf16_lossy(&desc.Description[..end])))
}

const NVIDIA: u32 = 0x10DE;

/// The card the game runs on.
pub(super) fn card_is(device: &ID3D12Device) {
    if let Some((vendor, name)) = adapter(device) {
        let _ = ARCH.set(if vendor == NVIDIA { of_name(&name) } else { Arch::Other });
    }
}

pub(super) fn is_geforce_rtx50(device: &ID3D12Device) -> bool {
    adapter(device).is_some_and(|(vendor, name)| vendor == NVIDIA && geforce_rtx50_name(&name))
}

pub(super) fn geforce_rtx50_name(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    let name = name.trim().strip_prefix("NVIDIA ").unwrap_or(name.trim());
    let Some(model) = name.strip_prefix("GEFORCE RTX ").and_then(|tail| tail.split_whitespace().next()) else { return false };
    matches!(model, "5050" | "5060" | "5070" | "5080" | "5090")
}

pub(super) fn arch() -> Arch {
    ARCH.get().copied().unwrap_or(Arch::Other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cards_name_says_its_series() {
        let of = |name: &str| of_name(name);
        assert_eq!([of("NVIDIA GeForce RTX 4070 Laptop GPU"), of("NVIDIA RTX 6000 Ada Generation")], [Arch::Ada; 2]);
        assert_eq!([of("NVIDIA GeForce RTX 5090"), of("NVIDIA GeForce RTX 5060 Ti")], [Arch::Blackwell; 2]);
        assert_eq!([of("NVIDIA GeForce RTX 3090"), of("NVIDIA GeForce RTX 2060"), of("Quadro RTX 5000")], [Arch::AmpereTuring; 3]);
        assert_eq!([of("NVIDIA GeForce GTX 1080 Ti"), of("Quadro P4000")], [Arch::Other; 2]);
    }
}
