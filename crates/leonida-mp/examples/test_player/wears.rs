//! `--tenue`: a player who wears what the host wears, or nothing of it. What the host says of its clothes is kept as
//! heard and said as the player's own, as `leonida-coop` says its own (`submit_local_ped_bag_full`): at once when it
//! changes, twice more 0.6 s apart, then every 3.5 s. Its numbers are the game's and are not printed.

use leonida_mp::*;

use crate::Outfit;

const TWICE_MORE_MS: u32 = 600;
const AGAIN_MS: u32 = 3_500;

pub struct Wears {
    how: Outfit,
    bag: Option<BagKind>,
    tracker: StateBagTracker,
}

impl Wears {
    pub fn new(how: Outfit) -> Self {
        Self { how, bag: None, tracker: StateBagTracker::new(TWICE_MORE_MS) }
    }

    /// Whether the player is the same person as the host: the clothes of another model are not in the game for theirs.
    pub fn as_the_host(&self) -> bool {
        self.how != Outfit::Own
    }

    /// The host's clothes, heard. How many pieces the player puts on, when that is new.
    pub fn host(&mut self, bag: &BagKind) -> Option<usize> {
        let BagKind::PedAppearance { .. } = bag else { return None };
        let mut mine = bag.clone();
        match self.how {
            Outfit::Own => return None,
            Outfit::Host => {}
            Outfit::Bare => {
                if let BagKind::PedAppearance { items, appearance_flags, .. } = &mut mine {
                    // An empty list alone leaves the game to choose; this mark says there is nothing on.
                    items.clear();
                    *appearance_flags |= PED_APPEARANCE_FLAG_STRIPPED;
                }
            }
        }
        if self.bag.as_ref() == Some(&mine) {
            return None;
        }
        self.bag = Some(mine);
        self.pieces()
    }

    pub fn pieces(&self) -> Option<usize> {
        match &self.bag {
            Some(BagKind::PedAppearance { items, .. }) => Some(items.len()),
            _ => None,
        }
    }

    /// Somebody new is there: they are told at once.
    pub fn somebody_came(&mut self) {
        self.tracker.trigger_resync(2);
    }

    /// The packet to send now, if one is due.
    pub fn due(&mut self, me: u32, now_ms: u32) -> Option<Vec<u8>> {
        let bag = self.bag.clone()?;
        let mut packet = StateBagPacket { peer_id: me, bag_seq: 0, flags: BAG_FLAG_FULL_SNAPSHOT, bag };
        let digest = StateBagTracker::digest_bytes(&packet.encode()[14..]);
        let (seq, again) = self.tracker.poll_transmit_with_heartbeat(digest, now_ms, 2, AGAIN_MS)?;
        packet.bag_seq = seq;
        if again {
            packet.flags |= BAG_FLAG_RETRANSMIT;
        }
        Some(packet.encode())
    }

    /// What each state says of it.
    pub fn revision(&self) -> u16 {
        self.tracker.current_seq()
    }

    pub fn says(&self) -> String {
        match (self.how, self.pieces()) {
            (Outfit::Own, _) => String::new(),
            (_, None) => " | tenue de l'hôte pas encore reçue".to_owned(),
            (Outfit::Bare, _) => " | sans vêtements".to_owned(),
            (_, Some(n)) => format!(" | tenue de l'hôte : {n} pièces"),
        }
    }
}
