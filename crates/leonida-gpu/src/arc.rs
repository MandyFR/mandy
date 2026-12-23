//! Which Intel card runs the title: its generation by its PCI device id. What a default asks of it is asked of
//! [`on_windows`], which has nothing to say of a card of another maker, nor of an Intel card under Wine or Proton (another
//! driver): an NVIDIA or AMD card never takes a path chosen here.
//!
//! The defaults are those with which a player's Arc B580 ran for over 40 minutes where its driver stopped it within
//! minutes before (`DXGI_ERROR_DEVICE_HUNG`, reads of the driver's own command memory). Some of them only cost time on
//! an Arc of the A series, measured on an A580 and an A750 that ran without them: those ask [`Card::careful`]. Each has a
//! switch of its own, which goes before the card.
// Adapted: see docs/credits.md.

use std::sync::OnceLock;

/// Intel's PCI vendor id.
pub(crate) const INTEL: u32 = 0x8086;

/// The generation of an Intel chip's graphics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Xe {
    /// The A series (A310 to A770), and the Arc graphics of a Core Ultra 100 or 200H processor, on the same driver.
    One,
    /// The B series (B570, B580), and the Arc 130V and 140V of a Core Ultra 200V.
    Two,
}

/// An Intel card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Card {
    /// Its PCI device id.
    device: u32,
    /// `None` for an id the table does not know: graphics from before Arc, or after this version.
    generation: Option<Xe>,
}

impl Card {
    /// The Intel card of PCI device id `device`.
    fn of(device: u32) -> Card {
        let generation = match device & 0xFF00 {
            0x5600 | 0x7D00 => Some(Xe::One),
            0xE200 | 0x6400 => Some(Xe::Two),
            _ => None,
        };
        Card { device, generation }
    }

    /// Whether it takes the defaults that cost time and that the A series ran without: any card but one of those, so
    /// that a card not known here is as safe as can be.
    pub(crate) fn careful(self) -> bool {
        self.generation != Some(Xe::One)
    }

    /// Whether it is of the B series or its processors' graphics.
    pub(crate) fn second(self) -> bool {
        self.generation == Some(Xe::Two)
    }
}

/// The Intel card of PCI `vendor` and `device` ids, none for another maker's.
pub(crate) fn of_ids(vendor: u32, device: u32) -> Option<Card> {
    (vendor == INTEL).then(|| Card::of(device))
}

/// The host's card where it is Intel's and its Direct3D 12 driver is Intel's own: not under Wine or Proton. None for
/// another maker's card, and before there is a host.
pub(crate) fn on_windows() -> Option<Card> {
    static CARD: OnceLock<Option<Card>> = OnceLock::new();
    if let Some(&card) = CARD.get() {
        return card;
    }
    let host = crate::host::host_if_initialized()?;
    *CARD.get_or_init(|| of_ids(host.adapter_vendor_id()?, host.device_id()?).filter(|_| !crate::host::on_wine()))
}

/// A switch of one of these defaults: what the variable `name` says (`0` or `off`, `1` or `on`), else what `default` says
/// of the host's Intel card, and off with no such card.
pub(crate) fn switch(name: &str, default: fn(Card) -> bool) -> bool {
    switch_for(std::env::var(name).ok().as_deref(), default, on_windows())
}

/// [`switch`] with the variable saying `asked`, on `card`.
fn switch_for(asked: Option<&str>, default: fn(Card) -> bool, card: Option<Card>) -> bool {
    leonida_shader::emit::amd::switch_word(asked).unwrap_or(card.is_some_and(default))
}

/// For a default that every Intel card takes ([`switch`]).
pub(crate) fn any(_: Card) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generation_by_the_device_id() {
        let of = |id| of_ids(INTEL, id).and_then(|c| c.generation);
        for (id, generation) in [
            (0x56A0, Xe::One), // Arc A770
            (0x56A1, Xe::One), // Arc A750
            (0x56A2, Xe::One), // Arc A580
            (0x56A5, Xe::One), // Arc A380
            (0x7D55, Xe::One), // Core Ultra 7 155H
            (0x7D51, Xe::One), // Core Ultra 9 285H
            (0xE20B, Xe::Two), // Arc B580
            (0xE20C, Xe::Two), // Arc B570
            (0x64A0, Xe::Two), // Core Ultra 7 258V
        ] {
            assert_eq!(of(id), Some(generation), "{id:#06x}");
        }
        // UHD and Iris Xe graphics, and a generation after this version's.
        for id in [0x9A49, 0x46A6, 0xA780, 0xB080, 0] {
            assert_eq!(of(id), None, "{id:#06x}");
        }
    }

    /// What the defaults of this module's callers stand on: no card of NVIDIA's or AMD's is ever taken for one, not even
    /// one whose device id is also an Arc's.
    #[test]
    fn no_card_of_another_maker_is_taken_for_an_arc() {
        for vendor in [0x10DE, 0x1002, 0x1414, 0x5143, 0] {
            for device in [0xE20B, 0x56A0, 0x7D55, 0x2820, 0x7550] {
                assert_eq!(of_ids(vendor, device), None, "{vendor:#06x}:{device:#06x}");
            }
        }
    }

    #[test]
    fn only_the_a_series_goes_without_the_costly_defaults() {
        for id in [0x56A0, 0x56A2, 0x7D55] {
            assert!(!Card::of(id).careful() && !Card::of(id).second(), "{id:#06x}");
        }
        for id in [0xE20B, 0x64A0] {
            assert!(Card::of(id).careful() && Card::of(id).second(), "{id:#06x}");
        }
        assert!(Card::of(0xB080).careful() && !Card::of(0xB080).second(), "a card not known here");
    }

    #[test]
    fn a_switch_goes_before_the_card_and_no_card_is_off() {
        let (a580, b580) = (Some(Card::of(0x56A2)), Some(Card::of(0xE20B)));
        for card in [a580, b580] {
            assert!(switch_for(None, any, card));
            assert!(!switch_for(Some("0"), any, card) && !switch_for(Some(" off "), any, card));
            assert!(switch_for(Some("1"), |_| false, card));
        }
        assert!(switch_for(None, Card::careful, b580) && !switch_for(None, Card::careful, a580));
        assert!(!switch_for(None, any, None), "an NVIDIA or AMD card, or Wine");
        assert!(switch_for(Some("on"), any, None));
        assert!(switch_for(Some("?"), any, b580) && !switch_for(Some("?"), any, None), "a word that says nothing");
    }
}
