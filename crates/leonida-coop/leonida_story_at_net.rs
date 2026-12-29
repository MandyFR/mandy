// Whether the players' own stories stand at the same place, included into `coop.rs`. Written for Leonida.
//
// A guest's game goes on running its own story's scripts beside the host's world: a place that story has opened, somebody
// it has sent away, its marks on the map. With two stories at one place both games have the same of it; else what one sees
// the other may not, and nothing said so. Each game says where its story stands; nothing of the title is changed by it.

use menyoo_mp_proto::story_at::StoryAtPacket;

/// Where this player's story stands (0: not known), and what is known of the others'.
struct Stories {
    own: u32,
    others: Vec<StoryOf>,
    when: Said,
    /// To whom it was said.
    to: Vec<u32>,
}

struct StoryOf {
    id: u32,
    mission: u32,
    /// Whether it was where this player's was when both were first known: a mission the host then ends together with
    /// the others counts in the host's story alone, and is no news.
    same: Option<bool>,
}

static STORIES: Mutex<Stories> =
    Mutex::new(Stories { own: 0, others: Vec::new(), when: Said::NEVER, to: Vec::new() });
/// So often, and oftener when somebody comes ([`Said`]).
const STORY_AT_EVERY_MS: u64 = 10_000;

fn stories() -> std::sync::MutexGuard<'static, Stories> {
    STORIES.lock().unwrap_or_else(|e| e.into_inner())
}

impl Stories {
    fn compare(&mut self) {
        let own = self.own;
        for other in self.others.iter_mut().filter(|o| o.same.is_none() && own != 0) {
            other.same = Some(other.mission == own);
        }
    }

    fn hear(&mut self, id: u32, mission: u32) {
        match self.others.iter_mut().find(|o| o.id == id) {
            Some(known) => known.mission = mission,
            None => self.others.push(StoryOf { id, mission, same: None }),
        }
        self.compare();
    }
}

/// The title's word on this player's story ([`crate::hook`]), at an update.
pub(crate) fn leonida_story_is_at(mission: u32) {
    let mut stories = stories();
    if mission != 0 {
        stories.own = mission;
        stories.compare();
    }
}

fn say_story_at(rt: &CoopRuntime, now_ms: u64) {
    if rt.door.is_none() || rt.peers.is_empty() {
        return;
    }
    let mut stories = stories();
    if stories.own == 0 {
        return;
    }
    let there: Vec<u32> = rt.peers.iter().map(|p| p.peer_id).collect();
    let new = there.iter().any(|id| !stories.to.contains(id));
    let mut room = room_to_say_again(now_ms);
    if !stories.when.is_due(new, STORY_AT_EVERY_MS, now_ms, &room) {
        return;
    }
    room.takes(1);
    drop(room);
    stories.to = there;
    let mission = stories.own;
    drop(stories);
    send_raw_to_all_locked(rt, &StoryAtPacket { peer_id: rt.local_peer_id, mission }.encode());
}

/// The host's is what counts for a guest, and every guest's for the host.
fn hear_story_at(rt: &CoopRuntime, heard: StoryAtPacket) {
    let counts = |id: u32| {
        rt.peers.iter().any(|p| p.peer_id == id) && (rt.mode == COOP_MODE_HOST || id == rt.host_peer_id)
    };
    let mut stories = stories();
    stories.others.retain(|o| counts(o.id));
    if counts(heard.peer_id) {
        stories.hear(heard.peer_id, heard.mission);
    }
}

fn forget_stories() {
    *stories() = Stories { own: 0, others: Vec::new(), when: Said::NEVER, to: Vec::new() };
}

/// Whether the host's story stood elsewhere than this player's as they met; for the host, that of any guest.
pub fn leonida_another_story() -> bool {
    is_active() && stories().others.iter().any(|o| o.same == Some(false))
}

#[cfg(test)]
mod story_at_tests {
    use super::*;

    fn none() -> Stories {
        Stories { own: 0, others: Vec::new(), when: Said::NEVER, to: Vec::new() }
    }

    #[test]
    fn two_stories_are_compared_once_both_are_known() {
        let mut s = none();
        s.hear(7, 0x30);
        assert_eq!(s.others[0].same, None, "this player's is not known yet");
        s.own = 0x10;
        s.compare();
        assert_eq!(s.others[0].same, Some(false));
        s.hear(8, 0x10);
        assert_eq!(s.others[1].same, Some(true));
        // The host's goes on by a mission played together: no news.
        s.hear(8, 0x11);
        assert_eq!((s.others.len(), s.others[1].same), (2, Some(true)));
    }
}
