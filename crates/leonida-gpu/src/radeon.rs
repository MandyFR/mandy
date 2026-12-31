//! Which AMD card runs the title: its generation by its PCI device id, whatever its driver offers, and whether its
//! driver is one of before those this layer was written against. What a default asks of it is asked of [`card`], which
//! has nothing to say of a card of another maker: an NVIDIA or Intel card never takes a path chosen here.
//!
//! The ids are those the public PCI id lists give the chips. An id not in the table is an AMD card of no known
//! generation, and gets no default that follows one. `leonida_shader::emit::rdna2_device` and `rx_9000_device` are the
//! translation's own, narrower tables, part of the translation cache's key: the tests hold the two to one answer.
// Adapted: see docs/credits.md.

use std::sync::OnceLock;

/// AMD's PCI vendor id.
const AMD: u32 = 0x1002;

/// The generation of an AMD chip's graphics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Rdna {
    /// RX 5000: no ray tracing.
    One,
    /// An ASRock BC-250: RDNA 1 with instructions for ray tracing (GFX1013). Linux alone has a driver for it.
    OneAndRays,
    /// RX 6000, and the processors with a Radeon 680M or 660M, a Steam Deck's, a desktop Ryzen's own graphics.
    Two,
    /// RX 7000, and the processors with a Radeon 780M, 760M or 740M.
    Three,
    /// The processors with a Radeon 890M, 880M, 860M, 840M, 8060S, 8050S or 8040S.
    ThreeAndHalf,
    /// RX 9000.
    Four,
}

impl Rdna {
    /// For the log.
    fn name(self) -> &'static str {
        match self {
            Rdna::One => "RDNA 1 (RX 5000)",
            Rdna::OneAndRays => "RDNA 1 with ray tracing (BC-250)",
            Rdna::Two => "RDNA 2 (RX 6000)",
            Rdna::Three => "RDNA 3 (RX 7000)",
            Rdna::ThreeAndHalf => "RDNA 3.5",
            Rdna::Four => "RDNA 4 (RX 9000)",
        }
    }
}

/// An AMD card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Card {
    /// Its PCI device id.
    device: u32,
    /// `None` for an id the table does not know.
    generation: Option<Rdna>,
    /// A processor's own graphics, by the table.
    integrated: bool,
}

impl Card {
    /// The AMD card of PCI device id `device`.
    fn of(device: u32) -> Card {
        use Rdna::*;
        let (generation, integrated) = match device {
            // Navi 10, 14, 12.
            0x7310..=0x731F | 0x7340..=0x734F | 0x7360..=0x736F => (Some(One), false),
            // Cyan Skillfish, the BC-250's (two).
            0x13FE | 0x143F => (Some(OneAndRays), true),
            // Navi 33's laptop part, among Navi 23's ids (RX 7600M XT).
            0x73F0 => (Some(Three), false),
            // Navi 21, 22, 23; Navi 24.
            0x73A0..=0x73FF | 0x7420..=0x743F => (Some(Two), false),
            // Navi 31, 32, 33.
            0x7440..=0x749F => (Some(Three), false),
            // Navi 48, Navi 44.
            0x7550..=0x755F | 0x7590..=0x759F => (Some(Four), false),
            // Van Gogh (two), Mendocino, Rembrandt, Raphael, Granite Ridge.
            0x163F | 0x1435 | 0x1506 | 0x1681 | 0x164E | 0x13C0 => (Some(Two), true),
            // Phoenix (three), Hawk Point (two).
            0x15BF | 0x15C8 | 0x164F | 0x1900 | 0x1901 => (Some(Three), true),
            // Strix Point, Strix Halo, Krackan Point (two).
            0x150E | 0x1586 | 0x1114 | 0x1902 => (Some(ThreeAndHalf), true),
            _ => (None, false),
        };
        Card { device, generation, integrated }
    }

    /// A Radeon RX 9000: the cards AMD's networks for ray tracing are made for ([`crate::regeneration`]).
    pub(crate) fn is_rx_9000(&self) -> bool {
        self.generation == Some(Rdna::Four)
    }

    /// Whether its graphics are of RDNA 2 or later: those that trace rays, on which other ports measured the defaults
    /// that ask this. False for an id the table does not know, and for a BC-250, on which nobody measured them.
    pub(crate) fn traces(&self) -> bool {
        self.generation.is_some_and(|g| g >= Rdna::Two)
    }

    /// An ASRock BC-250: what its player is told of a driver that lacks something is another thing
    /// ([`crate::refusal`]).
    pub(crate) fn is_bc_250(&self) -> bool {
        self.generation == Some(Rdna::OneAndRays)
    }
}

/// The AMD card of PCI `vendor` and `device` ids, none for another maker's.
pub(crate) fn of_ids(vendor: u32, device: u32) -> Option<Card> {
    (vendor == AMD).then(|| Card::of(device))
}

/// The host's card where it is AMD's; none for another maker's card, and before there is a host.
pub(crate) fn card() -> Option<Card> {
    static CARD: OnceLock<Option<Card>> = OnceLock::new();
    if let Some(&card) = CARD.get() {
        return card;
    }
    let host = crate::host::host_if_initialized()?;
    *CARD.get_or_init(|| of_ids(host.adapter_vendor_id()?, host.device_id()?))
}

/// The host's card where it is AMD's and its Direct3D 12 driver is AMD's own: not under Wine or Proton.
pub(crate) fn on_windows() -> Option<Card> {
    card().filter(|_| !crate::host::on_wine())
}

/// Whether the driver is one of before those this layer was written against: a card of RDNA 3 or later whose driver
/// has no buffer views by byte offset (`byte_views`). Every driver of November 2026 gives them on these cards; the
/// one of March 2026 (Adrenalin 26.3.1) does not, another port found on an RX 9070 XT. An RX 6000 card has them with
/// no driver, so nothing is known there.
fn driver_too_old(card: Card, byte_views: bool) -> bool {
    !byte_views && card.generation.is_some_and(|g| g >= Rdna::Three)
}

/// Says which AMD card it is, and that its driver is old where it is: at the start, once `byte_views` is known
/// ([`crate::byteviews`], asked of Microsoft's runtime where it can answer). Nothing on another maker's card.
pub(crate) fn say(byte_views: bool) {
    let Some(card) = on_windows() else { return };
    let line = line(card);
    tracing::info!("{line}");
    leonida_core::runinfo::set("radeon", line);
    if driver_too_old(card, byte_views) {
        const OLD: &str = "AMD driver: it is older than the drivers this version was written against, and the game may \
                           lose the card or show wrong pictures; install the newest Adrenalin driver from amd.com";
        tracing::warn!("{OLD}");
        println!("gpu            {OLD}");
    }
}

/// The card's line in the log.
fn line(card: Card) -> String {
    let what = card.generation.map_or("of a generation this version does not know", Rdna::name);
    let place = if card.integrated { ", a processor's own graphics" } else { "" };
    format!("AMD card: {what}{place}, device {:#06x}", card.device)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generation_by_the_device_id() {
        let of = |id| of_ids(AMD, id).and_then(|c| c.generation);
        for (id, generation) in [
            (0x731F, Rdna::One),            // RX 5700 XT
            (0x7340, Rdna::One),            // RX 5500 XT
            (0x13FE, Rdna::OneAndRays),     // BC-250
            (0x143F, Rdna::OneAndRays),     // the same chip
            (0x73BF, Rdna::Two),            // RX 6800 XT, 6900 XT
            (0x73A5, Rdna::Two),            // RX 6950 XT
            (0x73DF, Rdna::Two),            // RX 6700 XT
            (0x73EF, Rdna::Two),            // RX 6650 XT
            (0x73FF, Rdna::Two),            // RX 6600 XT, 6600
            (0x743F, Rdna::Two),            // RX 6500 XT
            (0x73F0, Rdna::Three),          // RX 7600M XT
            (0x744C, Rdna::Three),          // RX 7900 XTX, 7900 XT, 7900 GRE
            (0x747E, Rdna::Three),          // RX 7800 XT, 7700 XT
            (0x7480, Rdna::Three),          // RX 7600
            (0x7550, Rdna::Four),           // RX 9070 XT, 9070
            (0x7590, Rdna::Four),           // RX 9060 XT
            (0x1681, Rdna::Two),            // Radeon 680M
            (0x163F, Rdna::Two),            // Steam Deck
            (0x15BF, Rdna::Three),          // Radeon 780M
            (0x1900, Rdna::Three),          // Radeon 780M
            (0x164F, Rdna::Three),          // one more of Phoenix
            (0x1902, Rdna::ThreeAndHalf),   // one more of Krackan Point
            (0x150E, Rdna::ThreeAndHalf),   // Radeon 890M
            (0x1586, Rdna::ThreeAndHalf),   // Radeon 8060S
        ] {
            assert_eq!(of(id), Some(generation), "{id:#06x}");
        }
        // Vega, Polaris, an Instinct, and ids between the ranges.
        for id in [0x687F, 0x67DF, 0x74A1, 0x7400, 0x7500, 0x7560, 0] {
            assert_eq!(of(id), None, "{id:#06x}");
        }
    }

    #[test]
    fn a_processors_own_graphics_are_known_as_such() {
        for id in [0x1681, 0x163F, 0x164E, 0x15BF, 0x164F, 0x1900, 0x150E, 0x1586, 0x1902, 0x13FE] {
            assert!(Card::of(id).integrated, "{id:#06x}");
        }
        for id in [0x73BF, 0x7480, 0x7550, 0x731F] {
            assert!(!Card::of(id).integrated, "{id:#06x}");
        }
    }

    /// What the defaults of this module's callers stand on: no card of NVIDIA's or Intel's is ever taken for one, not
    /// even one whose device id is also a Radeon's.
    #[test]
    fn no_card_of_another_maker_is_taken_for_a_radeon() {
        for vendor in [0x10DE, 0x8086, 0x1414, 0x5143, 0] {
            for device in [0x7550, 0x744C, 0x73BF, 0x1681, 0x2684, 0xE20B] {
                assert_eq!(of_ids(vendor, device), None, "{vendor:#06x}:{device:#06x}");
            }
        }
    }

    #[test]
    fn the_table_and_the_translations_agree() {
        for id in 0..=0xFFFF {
            let card = Card::of(id);
            if leonida_shader::emit::rdna2_device(id) {
                assert_eq!((card.generation, card.integrated), (Some(Rdna::Two), false), "{id:#06x}");
            }
            if card.generation == Some(Rdna::Two) && !card.integrated {
                assert!(leonida_shader::emit::rdna2_device(id), "{id:#06x}");
            }
            if leonida_shader::emit::rx_9000_device(id) {
                assert_eq!(card.generation, Some(Rdna::Four), "{id:#06x}");
            }
        }
    }

    #[test]
    fn only_a_known_card_of_rdna_2_or_later_traces() {
        for id in [0x73FF, 0x7480, 0x7550, 0x1586, 0x1681] {
            assert!(Card::of(id).traces(), "{id:#06x}");
        }
        for id in [0x731F, 0x67DF, 0x1234, 0x13FE] {
            assert!(!Card::of(id).traces(), "{id:#06x}");
        }
    }

    #[test]
    fn a_bc_250_is_known_and_no_other_card_is_one() {
        for id in 0..=0xFFFF {
            assert_eq!(Card::of(id).is_bc_250(), matches!(id, 0x13FE | 0x143F), "{id:#06x}");
        }
        for vendor in [0x10DE, 0x8086, 0] {
            assert!(of_ids(vendor, 0x13FE).is_none(), "{vendor:#06x}");
        }
    }

    #[test]
    fn an_old_driver_is_told_by_the_views_it_lacks_and_only_from_rdna_3_on() {
        for id in [0x7550, 0x7480, 0x1586] {
            assert!(driver_too_old(Card::of(id), false), "{id:#06x}");
            assert!(!driver_too_old(Card::of(id), true), "{id:#06x}");
        }
        for id in [0x73BF, 0x1681, 0x731F, 0x1234] {
            assert!(!driver_too_old(Card::of(id), false), "{id:#06x}");
        }
    }

    #[test]
    fn the_line_names_the_card() {
        assert_eq!(line(Card::of(0x7480)), "AMD card: RDNA 3 (RX 7000), device 0x7480");
        assert_eq!(line(Card::of(0x1586)), "AMD card: RDNA 3.5, a processor's own graphics, device 0x1586");
        assert_eq!(line(Card::of(0x13FE)), "AMD card: RDNA 1 with ray tracing (BC-250), a processor's own graphics, device 0x13fe");
        assert_eq!(line(Card::of(0x1234)), "AMD card: of a generation this version does not know, device 0x1234");
    }
}
