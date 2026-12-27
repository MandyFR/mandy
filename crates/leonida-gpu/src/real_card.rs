//! The PC's cards as they are, noted before anything is loaded that says otherwise. Written for Leonida.
//!
//! A frame generation tool can have DXGI give an RTX 30 as an RTX 4090, for DLSS to offer what it offers there. Mandy asked
//! after it was loaded: the game had the translations of the other generation (`crate::by_generation`) and looked for its
//! pipelines in the other card's folder (`crate::pipeline::BlobScope`), while the first start, which loads no tool, had made
//! them for the card that is there. So the game made hundreds of them as it was played, some for ten seconds each.
//!
//! What is drawn and kept goes by [`of`]. What the title, DLSS and the frame generation are told is left as the tool has it.

use std::sync::{Once, OnceLock};

use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_DESC1, IDXGIFactory1};

static NOTED: OnceLock<Vec<DXGI_ADAPTER_DESC1>> = OnceLock::new();

/// Notes the cards as DXGI gives them now: before the first tool is loaded. A second time changes nothing.
pub fn note() {
    NOTED.get_or_init(|| {
        // SAFETY: plain queries of a factory and of its adapters.
        let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() };
        let each = |factory: IDXGIFactory1| (0..32).map_while(move |n| unsafe { factory.EnumAdapters1(n) }.ok());
        let cards: Vec<_> = factory.into_iter().flat_map(each).filter_map(|adapter| unsafe { adapter.GetDesc1() }.ok()).collect();
        if cards.is_empty() {
            println!("card           Windows named none at the start: a tool that has it as another is not noticed");
        }
        cards
    });
}

/// The card `given` describes, as it was noted; `given` itself where it was not.
pub(crate) fn of(given: DXGI_ADAPTER_DESC1) -> DXGI_ADAPTER_DESC1 {
    let real = among(NOTED.get().map_or(&[], Vec::as_slice), given);
    if (real.VendorId, real.DeviceId) != (given.VendorId, given.DeviceId) {
        static SAID: Once = Once::new();
        SAID.call_once(|| {
            println!(
                "card           a tool has it as {} ({:#06x}); its shaders stay those of the card that is there: {} ({:#06x})",
                name(&given), given.DeviceId, name(&real), real.DeviceId
            );
        });
    }
    real
}

/// By the number Windows gives a card while it runs: a tool that changes the name leaves it, for the device is made with it.
fn among(noted: &[DXGI_ADAPTER_DESC1], given: DXGI_ADAPTER_DESC1) -> DXGI_ADAPTER_DESC1 {
    noted.iter().find(|card| card.AdapterLuid == given.AdapterLuid).copied().unwrap_or(given)
}

fn name(card: &DXGI_ADAPTER_DESC1) -> String {
    let end = card.Description.iter().position(|&c| c == 0).unwrap_or(card.Description.len());
    String::from_utf16_lossy(&card.Description[..end])
}

#[cfg(test)]
mod tests {
    use windows::Win32::Foundation::LUID;

    use super::*;

    fn card(luid: u32, device: u32, named: &str) -> DXGI_ADAPTER_DESC1 {
        let mut desc = DXGI_ADAPTER_DESC1 { VendorId: 0x10de, DeviceId: device, AdapterLuid: LUID { LowPart: luid, HighPart: 0 }, ..Default::default() };
        for (to, from) in desc.Description.iter_mut().zip(named.encode_utf16()) {
            *to = from;
        }
        desc
    }

    /// As a player had it: an RTX 3070 given as an RTX 4090 once the tool was there.
    #[test]
    fn a_card_a_tool_gives_another_name_keeps_its_generation_and_its_pipelines() {
        use crate::by_generation::Generation;
        let (real, given) = (card(7, 0x2484, "NVIDIA GeForce RTX 3070"), card(7, 0x2684, "NVIDIA GeForce RTX 4090"));
        let noted = [card(3, 0x2882, "NVIDIA GeForce RTX 4060"), real];
        let is = among(&noted, given);
        assert_eq!((is.DeviceId, name(&is)), (0x2484, "NVIDIA GeForce RTX 3070".into()));
        assert_eq!(Generation::of(is.VendorId, is.DeviceId, &name(&is)), Some(Generation::Ampere));
        let folder = |desc| crate::pipeline::BlobScope::of(&desc, 5).unwrap().folder();
        assert_eq!(folder(is), folder(real), "the folder the first start filled");
        assert_ne!(folder(is), folder(given));
        // One that was not there, or none noted: as it is given.
        assert_eq!(among(&noted, card(9, 0x2684, "x")).DeviceId, 0x2684);
        assert_eq!(among(&[], given).DeviceId, 0x2684);
    }

    /// The cards of this PC, by the number the device has.
    #[test]
    fn the_cards_are_noted_with_the_number_the_device_has() {
        note();
        let noted = NOTED.get().unwrap();
        assert!(noted.iter().all(|card| of(*card).DeviceId == card.DeviceId));
        if let Some(luid) = crate::host::host().map(|host| unsafe { host.device.GetAdapterLuid() }) {
            assert!(noted.iter().any(|card| card.AdapterLuid == luid), "the host's card is among them");
        }
    }
}
