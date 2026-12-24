// A friend's vehicle that this player takes keeps nothing of the friend's: included into `hook.rs`. Written for Leonida.
//
// The others' vehicles stand here as copies that look as theirs do (`leonida_dress.rs`): with parts and paints this player
// may not have, or never could: some come with an edition of the title. The title has no mark that says so where a part is
// put on: neither its call for it nor what reads the parts asks what the player has; its shops do, in its scripts. A copy
// driven into a garage would have stayed there with the friend's parts on it.
//
// So a copy has what the title gave it here ([`AsMade`]) from the moment this player has its wheel: what was put on it for
// a friend comes off, what came off for that goes on again, and its kit, its plate and the light under it are its own. For
// as long as it stands nothing of a friend's goes on it any more. (Which of its model's colours it has stays: any car of
// that model may be made in it.) And a vehicle of this game's own world has nothing put on because a friend is in it.

/// Whether what is on a friend's vehicle goes on the one that stands for it here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FriendsParts {
    GoOn,
    /// The title has not given it all it gives one of its own yet.
    NotYet,
    /// This player took it, or it is one of this game's own world.
    Never,
}

/// What the title gave a copy, before anything of a friend's was put on.
#[derive(Clone, Debug, Default, PartialEq)]
struct AsMade {
    kit: u32,
    items: Vec<u32>,
    plate: [u8; 8],
    light: (Option<[u8; 3]>, u8),
}

#[derive(Clone, Debug)]
struct CopyHere {
    number: u32,
    since_ms: u64,
    made: Option<AsMade>,
    taken: bool,
    /// Its own plate and light were seen to, how often that was tried and when it is next; and whether they are on again.
    plate_and_light: bool,
    plate_tries: u32,
    plate_next_ms: u64,
    has_its_plate: bool,
    /// It was taken, and is as it was made.
    done: bool,
    asked_ms: u64,
    times: u32,
}

static COPIES_HERE: Mutex<std::collections::BTreeMap<u64, CopyHere>> = Mutex::new(std::collections::BTreeMap::new());
/// One was taken and still has something of a friend's.
static GIVES_PARTS_BACK: AtomicBool = AtomicBool::new(false);
/// What the title does not give back of its own after this many times is let be; what is a friend's never is.
const OWN_ASKED_TIMES: u32 = 3;
/// Its plate and light are tried again after this.
const PLATE_AGAIN_MS: u64 = 250;

fn copies_here() -> std::sync::MutexGuard<'static, std::collections::BTreeMap<u64, CopyHere>> {
    COPIES_HERE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The note of `veh`, made here for the session. (Those whose address another entity has since are of no use any more.)
fn copy_here<'a>(all: &'a mut std::collections::BTreeMap<u64, CopyHere>, rvas: &RvaTable, veh: u64, now_ms: u64) -> &'a mut CopyHere {
    let number = entity_number(rvas, veh);
    if all.get(&veh).is_none_or(|copy| copy.number != number) {
        all.retain(|veh, copy| entity_number(rvas, *veh) == copy.number);
        let copy = CopyHere {
            number,
            since_ms: now_ms,
            made: None,
            taken: false,
            plate_and_light: false,
            plate_tries: 0,
            plate_next_ms: 0,
            has_its_plate: false,
            done: false,
            asked_ms: 0,
            times: 0,
        };
        all.insert(veh, copy);
    }
    all.get_mut(&veh).expect("just put there")
}

/// Asked before anything of a friend's is put on `veh`; what the title gave it is noted then.
fn friends_parts(base: u64, rvas: &RvaTable, veh: u64) -> FriendsParts {
    if !made_here(rvas, veh) || LookCalls::of(base, rvas).is_none() {
        return FriendsParts::Never;
    }
    let now_ms = hook_monotonic_ms();
    let mut all = copies_here();
    let copy = copy_here(&mut all, rvas, veh, now_ms);
    if copy.taken {
        return FriendsParts::Never;
    }
    if copy.made.is_some() {
        return FriendsParts::GoOn;
    }
    let waits = now_ms.saturating_sub(copy.since_ms) < TITLE_SEES_WITHIN_MS;
    let Some(part) = item_part(base, rvas, veh) else {
        // (One that never gets that part has no parts.)
        return if waits { FriendsParts::NotYet } else { FriendsParts::GoOn };
    };
    let Some(items) = items_on(rvas, part).filter(|_| !waits || is_settled(part)) else { return FriendsParts::NotYet };
    copy.made = Some(AsMade {
        kit: kit_of(rvas, part),
        items,
        plate: read_veh_plate_8(base, rvas, veh),
        light: read_vehicle_neon_state(base, rvas, veh),
    });
    FriendsParts::GoOn
}

/// Whether this player took it: it is as the title made it, for good.
fn was_taken(rvas: &RvaTable, veh: u64) -> bool {
    copies_here().get(&veh).is_some_and(|copy| copy.taken && copy.number == entity_number(rvas, veh))
}

/// Whether the title has room for the two lists one vehicle needs. (To the last one: this does not wait.)
fn title_has_two_lists(base: u64, rvas: &RvaTable) -> bool {
    let at = rvas.leonida_rva("veh_mod_lists");
    let store = if at == 0 { None } else { trainer::safe_read::<u64>((base + at) as usize) };
    let read = |off: u64| store.filter(|store| *store > 0x10000).and_then(|store| trainer::safe_read::<u32>((store + off) as usize));
    let (Some(most), Some(in_use)) = (read(LISTS_MOST), read(LISTS_IN_USE)) else { return true };
    in_use.saturating_add(2) <= most
}

impl CopyHere {
    /// Goes on giving `veh` what the title gave it. Nothing is asked for one that is not all there, nor again while the title
    /// is at what was asked.
    fn as_made(&mut self, base: u64, rvas: &RvaTable, veh: u64, now_ms: u64) {
        let Some(made) = self.made.as_ref() else {
            // (Nothing was put on it.)
            self.done = true;
            return;
        };
        let Some(part) = can_be_dressed(base, rvas, veh, self.number) else { return };
        // (Before its parts: who writes on a plate takes off the part that says what is on it, which may be its own.)
        // Where the title has nothing to put one on yet it is tried again, and they wait for it.
        if !self.plate_and_light {
            if now_ms < self.plate_next_ms {
                return;
            }
            let text = std::str::from_utf8(&made.plate).unwrap_or_default().trim_end_matches('\0');
            let plate = text.is_empty() || read_veh_plate_8(base, rvas, veh) == made.plate || apply_vehicle_plate_text_on(base, rvas, veh, text);
            let light = read_vehicle_neon_state(base, rvas, veh) == made.light
                || apply_vehicle_neon_on(base, rvas, veh, made.light.0.unwrap_or([0; 3]), made.light.1);
            (self.has_its_plate, self.plate_tries) = (plate && light, self.plate_tries + 1);
            if !self.has_its_plate && self.plate_tries < OWN_ASKED_TIMES {
                self.plate_next_ms = now_ms + PLATE_AGAIN_MS;
                return;
            }
            self.plate_and_light = true;
        }
        let settled = is_settled(part);
        if self.asked_ms != 0 && !settled && now_ms.saturating_sub(self.asked_ms) < PUT_ON_WITHIN_MS {
            return;
        }
        let (Some(calls), Some(has)) = (LookCalls::of(base, rvas), items_on(rvas, part)) else { return };
        let [own, had] = [&made.items, &has].map(|of| of.iter().copied().collect::<std::collections::BTreeSet<u32>>());
        let (friends, lacks): (Vec<u32>, Vec<u32>) = (had.difference(&own).copied().collect(), own.difference(&had).copied().collect());
        let its_kit = made.kit == 0 || kit_of(rvas, part) == made.kit;
        if settled && its_kit && friends.is_empty() && (lacks.is_empty() || self.times > OWN_ASKED_TIMES) {
            let _ = commit_vehicle_color_state_to_shader(base, rvas, veh, self.number);
            self.done = true;
            let but = if self.has_its_plate { "" } else { "; its own plate, or the light under it, could not be put on again" };
            tracing::info!("online: a friend's vehicle this player took is as this game made it, with nothing of the friend's{but}");
            return;
        }
        if !title_has_two_lists(base, rvas) {
            return;
        }
        if !its_kit {
            (calls.kit)(part, made.kit);
        }
        friends.iter().for_each(|item| (calls.off)(part, *item, 0));
        lacks.iter().for_each(|item| (calls.on)(part, *item));
        (calls.paint)(veh);
        (self.asked_ms, self.times) = (now_ms.max(1), self.times + 1);
        if self.times > OWN_ASKED_TIMES && self.times.is_power_of_two() {
            tracing::warn!("online: a friend's vehicle this player took still has {} parts of the friend's: asked {} times", friends.len(), self.times);
        }
    }
}

/// At each update of a session's: `drives` is the vehicle this player, `me`, has the wheel of.
fn step_taken(base: u64, rvas: &RvaTable, drives: Option<u64>, me: u64) {
    let now_ms = hook_monotonic_ms();
    if let Some(veh) = drives.filter(|veh| made_here(rvas, *veh) && !was_taken(rvas, *veh)) {
        // (A friend at the wheel keeps it; no word of who sits there is this player's.)
        let wheel = resolve_driver_seat_idx(base, rvas, veh);
        if read_veh_seat_ped_safe(base, rvas, veh, wheel).is_none_or(|who| who == me) {
            copy_here(&mut copies_here(), rvas, veh, now_ms).taken = true;
            GIVES_PARTS_BACK.store(true, Ordering::Release);
        }
    }
    if !GIVES_PARTS_BACK.load(Ordering::Acquire) {
        return;
    }
    let mut all = copies_here();
    all.retain(|veh, copy| entity_number(rvas, *veh) == copy.number);
    all.iter_mut().filter(|(_, copy)| copy.taken && !copy.done).for_each(|(veh, copy)| copy.as_made(base, rvas, *veh, now_ms));
    GIVES_PARTS_BACK.store(all.values().any(|copy| copy.taken && !copy.done), Ordering::Release);
}
