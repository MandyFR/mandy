// The host's vehicles look at a guest's as they do at the host's: included into `hook.rs`. Written for Leonida.
//
// A car of the host's streets was made at the guest's by its model alone, and the title gave it what it gives any car it
// makes: a kit, colours, rims, stickers and parts by chance. Two players beside each other did not see one car the same. (Two
// colours could be told, with `LEONIDA_ONLINE_COLOURS=1`, which nobody had set.)
//
// All a vehicle of the title's has on it is a list of items in one part of it, by keys that are the same in every game: its
// paints and how they shine, its rims, its livery, bumpers, racks, windows ([`items_on`]). The title's own way to give one a
// certain look is to take off what is not on the list, and to put on what is missing (`0x3815be0`); it does the work itself
// at its next look at that vehicle, and paints it then (`0x12a9930`). What is no item is beside the list: the kit, a number
// that chance is taken from, and which of its model's colours it has ([`SEED`], [`COMBO`]).
//
// So a guest asks for all of that as soon as it hears of a vehicle, the nearest first ([`Wardrobe::ask`]), the host says it,
// and again when it changes ([`LooksTold`]), and the guest does what the title does ([`Wardrobe::put_on`]): once the vehicle
// has that part, and nothing waits in it. It is not seen before, for half a second at the most (`leonida_fresh.rs`). As many
// are seen to at an update as there is time for. A vehicle of the guest's own game, or that a player had, is left as it is;
// and nothing is unlocked: what is put on goes with the copy, and comes off if this player takes it (`leonida_taken.rs`).
//
// Only a vehicle that is all there is touched, and that is asked at each look ([`can_be_dressed`]).

/// In the part with a vehicle's items: the vehicle itself, the number that chance is taken from, which of its model's colours
/// it has, and the two lists of what waits to be put on and taken off, each with its length.
const ITEMS_OF: u64 = 0x8;
const SEED: u64 = 0x2C;
const COMBO: u64 = 0x61;
const ITEMS_WAIT: [u64; 2] = [0x288, 0x290];
const HOW_MANY_WAIT: u64 = 0xC;
/// In the part with a vehicle's dirt: how much there is, from 0 to 1.
const DIRT: u64 = 0xA4;
/// It is put on when it is off by this much, of 255.
const DIRT_STEP: u8 = 24;

/// What of an update the host's looks may take there, and here, in microseconds: before each vehicle it is asked whether
/// there is time for one more like the last ones ([`LookTakes`]). One is seen to in any case.
const LOOKS_SAID_US: f32 = 400.0;
/// So many are said at one update at the most: they are put into packets and sent besides.
const LOOKS_SAID_AT_ONCE: usize = 24;
const DRESSED_US: f32 = 600.0;
/// And so many at the most here: the title has its own work with each at its next look at it.
const DRESSED_AT_ONCE: usize = 6;
/// A vehicle's look is read again after this, and so many of those at one update: a spray shop is all that changes it.
const LOOK_AGAIN_MS: u64 = 10_000;
const LOOKED_AGAIN_AT_ONCE: usize = 2;
/// One that was looked at in vain so often comes after the others.
const IN_VAIN: u32 = 8;
/// What was asked for is asked for again after this.
const LOOK_ASKED_AGAIN_MS: u64 = 500;
/// The title takes this long at the most for what is asked of it; what is not on then is asked for again, so many times.
const PUT_ON_WITHIN_MS: u64 = 1_500;
const PUT_ON_TIMES: u8 = 3;
/// The look of one vehicle changes no more often than this: another at every word would have the title make all its parts
/// anew all the time.
const ANOTHER_LOOK_MS: u64 = 1_000;
/// What the title has not seen to for this long, as it may be with a vehicle nobody looks at, is not waited for any more.
const TITLE_SEES_WITHIN_MS: u64 = 3_000;
/// What is on the plate is read from no farther than this.
const PLATE_READ_M: f32 = 30.0;
/// More presets than the title has.
const PRESETS_MOST: u32 = 4_096;

const PART_OF: PrologueKey<34> = PrologueKey::new("get_veh_mod_comp", 0xb196_5990_c1e6_a2b0);
const PUT_ON: PrologueKey<34> = PrologueKey::new("veh_mod_comp_apply_item", 0xa5e9_619a_fe23_cd57);
const TAKE_OFF: PrologueKey<34> = PrologueKey::new("veh_mod_comp_remove_item", 0x1a5f_f9e6_6208_0c9b);
const SET_KIT: PrologueKey<34> = PrologueKey::new("veh_mod_comp_set_kit_hash", 0x5e41_919c_511d_0425);
const SET_COMBO: PrologueKey<34> = PrologueKey::new("veh_set_color_combo", 0xf090_567a_1192_2158);
const PAINT_ANEW: PrologueKey<34> = PrologueKey::new("veh_flush_visual_colors", 0x7500_4ebd_86fa_4b21);

/// How long this update's part has taken, and what one vehicle takes: the dearest of late, which counts for less with time.
#[derive(Clone, Copy, Debug, Default)]
struct LookTakes {
    one_us: f32,
}

impl LookTakes {
    /// Whether there is time for one more within `budget_us`. The first is always seen to.
    fn has_time(&self, began: Instant, first: bool, budget_us: f32) -> bool {
        first || began.elapsed().as_secs_f32() * 1e6 + self.one_us <= budget_us
    }

    fn took(&mut self, since: Instant) {
        self.one_us = (self.one_us * 0.9).max(since.elapsed().as_secs_f32() * 1e6);
    }
}

/// What the title's own way to give a vehicle a look calls. An item, a kit or a colour it does not have is nothing to them.
#[derive(Clone, Copy)]
struct LookCalls {
    /// The part of a vehicle with all that is on it, by the title's number; 0: none.
    part_of: extern "system" fn(u32) -> u64,
    /// `(the part, the item)`, and with whether the title is not to be told that there is work.
    on: extern "system" fn(u64, u32),
    off: extern "system" fn(u64, u32, u8),
    kit: extern "system" fn(u64, u32),
    /// `(the vehicle, which of its model's colours)`.
    combo: extern "system" fn(u64, u8),
    paint: extern "system" fn(u64),
}

impl LookCalls {
    fn find(base: u64, rvas: &RvaTable) -> Option<Self> {
        let at = |key: &PrologueKey<34>| {
            let at = (base + Some(rvas.leonida_rva(key.name)).filter(|rva| *rva != 0)?) as usize;
            let known = cfg!(test) || trainer::safe_read::<[u8; 34]>(at).is_some_and(|code| key.matches(&code));
            if !known {
                tracing::warn!("online: {}: other code there; vehicles keep the colours each game gives them", key.name);
            }
            known.then_some(at)
        };
        let (part_of, on, off) = (at(&PART_OF)?, at(&PUT_ON)?, at(&TAKE_OFF)?);
        let (kit, combo, paint) = (at(&SET_KIT)?, at(&SET_COMBO)?, at(&PAINT_ANEW)?);
        // SAFETY: the title's own functions, their first bytes just compared; or functions of the tests.
        Some(unsafe {
            Self {
                part_of: std::mem::transmute::<usize, extern "system" fn(u32) -> u64>(part_of),
                on: std::mem::transmute::<usize, extern "system" fn(u64, u32)>(on),
                off: std::mem::transmute::<usize, extern "system" fn(u64, u32, u8)>(off),
                kit: std::mem::transmute::<usize, extern "system" fn(u64, u32)>(kit),
                combo: std::mem::transmute::<usize, extern "system" fn(u64, u8)>(combo),
                paint: std::mem::transmute::<usize, extern "system" fn(u64)>(paint),
            }
        })
    }

    #[cfg(not(test))]
    fn of(base: u64, rvas: &RvaTable) -> Option<Self> {
        static FOUND: std::sync::OnceLock<Option<LookCalls>> = std::sync::OnceLock::new();
        *FOUND.get_or_init(|| Self::find(base, rvas))
    }

    #[cfg(test)]
    fn of(base: u64, rvas: &RvaTable) -> Option<Self> {
        Self::find(base, rvas)
    }
}

/// The part of a vehicle with all that is on it.
fn item_part(base: u64, rvas: &RvaTable, veh: u64) -> Option<u64> {
    let number = Some(entity_number(rvas, veh)).filter(|number| *number != 0)?;
    let part = Some((LookCalls::of(base, rvas)?.part_of)(number)).filter(|part| *part > 0x10000)?;
    (trainer::safe_read::<u64>((part + ITEMS_OF) as usize)? & !0xF == veh).then_some(part)
}

/// The same, of a vehicle that is all there, with all that the calls above follow without a look: the only ones they are made
/// for.
fn can_be_dressed(base: u64, rvas: &RvaTable, veh: u64, number: u32) -> Option<u64> {
    let whole = vehicle_is_all_there(base, rvas, veh, number) && dirt_part(base, rvas, veh).is_some();
    whole.then(|| item_part(base, rvas, veh)).flatten()
}

/// Whether nothing waits to be put on or taken off: the title has seen to it since.
fn is_settled(part: u64) -> bool {
    ITEMS_WAIT.iter().all(|at| {
        let list = trainer::safe_read::<u64>((part + at) as usize).unwrap_or(0);
        list <= 0x10000 || trainer::safe_read::<u32>((list + HOW_MANY_WAIT) as usize) == Some(0)
    })
}

/// The title's store of those lists, two for a vehicle that has something waiting in both: how many it has, and how many are
/// in use.
const LISTS_MOST: u64 = 0xC;
const LISTS_IN_USE: u64 = 0x10;

/// Whether the title has room for more lists: a quarter of them is left to itself. With none left it stops the game right
/// there, and a vehicle it does not come to look at, one that is hidden or far off, keeps its two until it does.
fn title_has_lists(base: u64, rvas: &RvaTable) -> bool {
    static SAID: AtomicU64 = AtomicU64::new(0);
    let at = rvas.leonida_rva("veh_mod_lists");
    let store = if at == 0 { None } else { trainer::safe_read::<u64>((base + at) as usize) };
    let read = |off: u64| store.filter(|store| *store > 0x10000).and_then(|store| trainer::safe_read::<u32>((store + off) as usize));
    let (Some(most), Some(in_use)) = (read(LISTS_MOST), read(LISTS_IN_USE)) else { return true };
    let has = u64::from(in_use) * 4 <= u64::from(most) * 3;
    if !has && (SAID.fetch_add(1, Ordering::Relaxed) + 1).is_power_of_two() {
        tracing::info!("online: no vehicle is dressed for now: {in_use} of the title's {most} lists of parts that wait are in use");
    }
    has
}

/// All that is on it, by the title's keys. `None`: more than can be said, or no list at all.
fn items_on(rvas: &RvaTable, part: u64) -> Option<Vec<u32>> {
    let or = |off: u64, usual: u64| if off != 0 { off } else { usual };
    let count = trainer::safe_read::<u32>((part + or(rvas.veh_mod_comp_installed_count_off, 0x304)) as usize)? as usize;
    let list = trainer::safe_read::<u64>((part + or(rvas.veh_mod_comp_installed_arr_off, 0x308)) as usize)?;
    if count == 0 {
        return Some(Vec::new());
    }
    if count > menyoo_mp_proto::cars::ITEMS_MOST || list <= 0x10000 {
        return None;
    }
    let mut bytes = vec![0u8; count * 8];
    if !trainer::safe_read_bytes(list as usize, &mut bytes) {
        return None;
    }
    let mut reader = trainer::FastSafeReader::new();
    let of = bytes.chunks_exact(8).map(|item| u64::from_le_bytes(item.try_into().unwrap_or_default()));
    let key = |item: u64| reader.read::<u32>((item + or(rvas.veh_mod_item_hash_off, 0x20)) as usize).filter(|key| *key != 0);
    of.filter(|item| *item > 0x10000).map(key).collect()
}

/// Which kits are whose, `(the model, the kit)`, by the title's list of its presets, read once: each preset says of which
/// model it is, and which kit it goes with. (Asked for each model as it came it was read once for each.)
fn kits_of_models(base: u64, rvas: &RvaTable) -> std::collections::BTreeSet<(u64, u32)> {
    let mut all = std::collections::BTreeSet::new();
    if rvas.veh_mod_preset_store == 0 || rvas.g_meta_pool_base == 0 {
        return all;
    }
    let mut reader = trainer::FastSafeReader::new();
    let mut at = |of: u64| reader.read::<u64>(of as usize).filter(|at| *at > 0x10000);
    let (store, pool) = (at(base + rvas.veh_mod_preset_store), at(base + rvas.g_meta_pool_base));
    let (Some(store), Some(pool)) = (store, pool) else { return all };
    let Some(list) = at(store + 0x18) else { return all };
    let many = reader.read::<u32>((store + 0x14) as usize).unwrap_or(0).min(PRESETS_MOST);
    for i in 0..u64::from(many) {
        let Some(from) = reader.read::<u32>((list + 4 * i) as usize) else { break };
        let entry = pool + u64::from(from);
        if from == 0 || reader.read::<u8>((entry + 0x19) as usize) != Some(1) {
            continue;
        }
        let model = reader.read::<u64>((entry + 0x28) as usize).filter(|model| *model != 0);
        let data = reader.read::<u64>((entry + 0x10) as usize).filter(|data| *data > 0x10000);
        let kit = data.and_then(|data| reader.read::<u32>((data + 0x10) as usize)).filter(|kit| *kit != 0);
        all.extend(model.zip(kit));
    }
    all
}

fn kit_of(rvas: &RvaTable, part: u64) -> u32 {
    let at = if rvas.veh_mod_comp_kit_hash_off != 0 { rvas.veh_mod_comp_kit_hash_off } else { 0x2E0 };
    trainer::safe_read::<u32>((part + at) as usize).unwrap_or(0)
}

/// The part with a vehicle's dirt.
fn dirt_part(base: u64, rvas: &RvaTable, veh: u64) -> Option<u64> {
    if rvas.fn_get_veh_dirt_comp == 0 {
        return None;
    }
    // SAFETY: the title's own look-up by an entity's number, which answers 0 for none, on its thread.
    let part_of: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + rvas.fn_get_veh_dirt_comp) as usize) };
    Some(part_of(entity_number(rvas, veh))).filter(|part| *part > 0x10000)
}

fn dirt_on(base: u64, rvas: &RvaTable, veh: u64) -> Option<u8> {
    let dirt = trainer::safe_read::<f32>((dirt_part(base, rvas, veh)? + DIRT) as usize)?;
    (0.0..=1.0).contains(&dirt).then_some((dirt * 255.0) as u8)
}

/// What a vehicle looks like, whatever number it goes by. `None`: the title is at it just now, and there is time to `wait`
/// for that. One that has no such part, or more on it than can be said, is said to have nothing: it is left as the other
/// game makes it.
fn look_of_vehicle(base: u64, rvas: &RvaTable, veh: u64, net_id: u32, model: u64, wait: bool) -> Option<crate::coop::CarLook> {
    let nothing = crate::coop::CarLook { net_id, model, combo: 0xFF, ..Default::default() };
    let Some(part) = item_part(base, rvas, veh) else { return Some(nothing) };
    if wait && !is_settled(part) {
        return None;
    }
    let Some(items) = items_on(rvas, part) else { return Some(nothing) };
    Some(crate::coop::CarLook {
        kit: kit_of(rvas, part),
        seed: trainer::safe_read::<u32>((part + SEED) as usize).unwrap_or(0),
        combo: trainer::safe_read::<u8>((part + COMBO) as usize).unwrap_or(0xFF),
        paint: read_vehicle_primary_rgb_2tier(base, rvas, veh),
        dirt: dirt_on(base, rvas, veh),
        plate: read_veh_plate_8(base, rvas, veh),
        items,
        ..nothing
    })
}

/// A number for all of a look that is put on, never 0: another one for another look. (Dirt comes and goes: only a good deal
/// of it counts.)
fn look_mark(look: &crate::coop::CarLook) -> u64 {
    let mut mark = 0xCBF2_9CE4_8422_2325u64;
    let mut add = |word: u64| mark = (mark ^ word).wrapping_mul(0x0000_0100_0000_01B3);
    [look.model, u64::from(look.kit), u64::from(look.seed), u64::from(look.combo), u64::from_le_bytes(look.plate)].into_iter().for_each(&mut add);
    add(u64::from(look.dirt.unwrap_or(0) / 64));
    look.items.iter().for_each(|item| add(u64::from(*item)));
    mark.max(1)
}

// ---- The host's side ----

/// What is told of looks to the guests: what each asked for and was not told yet, with since when it waits for the title; and
/// what each was told, with [`look_mark`] of it and when it was looked at last.
#[derive(Debug, Default)]
struct LooksTold {
    due: std::collections::VecDeque<(u32, LookOf, u64)>,
    told: std::collections::BTreeMap<(u32, u32), (u64, u64)>,
    said_ms: u64,
    said: usize,
    items: usize,
    most: usize,
    nothing: usize,
    again: usize,
    /// Of people: how many were told, with how many pieces, and of how many not all lists.
    people: usize,
    pieces: usize,
    cut: usize,
    took_us: u128,
    takes: LookTakes,
    /// How often each guest was back after their line was cut, and when they were told all again for it (`leonida_back.rs`).
    backs: std::collections::BTreeMap<u32, (u32, u64)>,
    /// What looks otherwise than a guest was told, and was said once since: when it is said again, to whom, and which. They
    /// ask for none they have a word on.
    twice: Vec<(u64, u32, u32)>,
}

/// So long after it changed.
const SAID_TWICE_AFTER_MS: [u64; 2] = [250, 1_000];

/// What a guest is told at one update.
#[derive(Debug, Default)]
struct LookAnswers {
    cars: Vec<crate::coop::CarLook>,
    people: Vec<Clothes>,
}

static LOOKS_TOLD: Mutex<Option<LooksTold>> = Mutex::new(None);

impl LooksTold {
    /// Guest `id` asked for these. (One that was told already was lost on the way.)
    fn asked(&mut self, id: u32, all: &[LookOf]) {
        let mut due: std::collections::BTreeSet<LookOf> = self.due.iter().filter(|due| due.0 == id).map(|due| due.1).collect();
        for one in all.iter().filter(|one| due.insert(**one)) {
            self.again += usize::from(one.seat.is_none() && self.told.remove(&(id, one.net_id)).is_some());
            self.due.push_back((id, *one, 0));
        }
    }

    /// Guest `id` may be back on the line: one that was sprayed meanwhile was told so once, and they ask for none they have a
    /// word on.
    fn who_is_back(&mut self, id: u32, now_ms: u64) {
        let back = crate::coop::leonida_times_back(id);
        let was = self.backs.get(&id).copied().unwrap_or_default();
        if back != was.0 && (was.1 == 0 || now_ms.saturating_sub(was.1) >= ALL_AGAIN_MS) {
            self.backs.insert(id, (back, now_ms.max(1)));
            let told: Vec<LookOf> = self.told.keys().filter(|who| who.0 == id).map(|who| LookOf::itself(who.1)).collect();
            self.asked(id, &told);
        }
    }

    /// What there is to tell guest `id` now: what they asked for, in the order they did; and of what they were told long ago,
    /// what looks otherwise since. As much of it as there is time for since `began`.
    fn answers(&mut self, base: u64, rvas: &RvaTable, id: u32, now_ms: u64, began: Instant) -> LookAnswers {
        let mut answers = LookAnswers::default();
        for (_, _, number) in self.twice.extract_if(.., |one| one.1 == id && now_ms >= one.0) {
            let one = LookOf::itself(number);
            if self.due.iter().all(|due| (due.0, due.1) != (id, one)) {
                self.due.push_back((id, one, 0));
            }
        }
        let look_at = |number: u32, wait: bool| {
            // (It went or goes, or is no vehicle: nothing is told, and nothing more asked once it is off the list.)
            let (_, entity) = the_hosts_own(number).filter(|one| one.0)?;
            if !vehicle_is_all_there(base, rvas, entity, number) {
                let is_made = wait && matches!(standing(base, rvas, entity, number), Standing::Whole | Standing::Making | Standing::Loose);
                return is_made.then_some(None);
            }
            Some(look_of_vehicle(base, rvas, entity, number, read_entity_model_hash64(entity), wait))
        };
        // (One that waits for the title goes behind the others.)
        let (mut waits, mut later) = (std::collections::VecDeque::new(), Vec::new());
        let mut first = true;
        while let Some(due) = self.due.pop_front() {
            let (whose, what, since_ms) = due;
            let said = answers.cars.len() + answers.people.len();
            if whose != id || said >= LOOKS_SAID_AT_ONCE || !self.takes.has_time(began, first, LOOKS_SAID_US) {
                waits.push_back(due);
                continue;
            }
            let one = Instant::now();
            let wait = since_ms == 0 || now_ms.saturating_sub(since_ms) < TITLE_SEES_WITHIN_MS;
            let is_told = if what.seat.is_none() && the_hosts_own(what.net_id).is_some_and(|one| one.0) {
                crate::coop::leonida_looks_are_told().then(|| look_at(what.net_id, wait)).flatten().map(|look| look.map(|look| answers.cars.push(look)))
            } else {
                let told = crate::coop::leonida_clothes_are_told().then(|| clothes_of(base, rvas, what)).flatten();
                told.filter(|is| wait || is.is_some()).map(|is| {
                    is.map(|(is, whole)| {
                        self.cut += usize::from(!whole);
                        answers.people.push(is);
                    })
                })
            };
            if is_told == Some(None) {
                later.push((whose, what, if since_ms == 0 { now_ms.max(1) } else { since_ms }));
            }
            self.takes.took(one);
            first = false;
        }
        waits.extend(later);
        self.due = waits;
        let long_ago = |told: &(u64, u64)| now_ms.saturating_sub(told.1) >= LOOK_AGAIN_MS;
        let mut old: Vec<(u64, u32)> = self.told.iter().filter(|(who, told)| who.0 == id && long_ago(told)).map(|(who, told)| (told.1, who.1)).collect();
        old.sort_unstable();
        for (_, number) in old.into_iter().take(LOOKED_AGAIN_AT_ONCE) {
            if !self.takes.has_time(began, first, LOOKS_SAID_US) {
                break;
            }
            first = false;
            match look_at(number, true) {
                Some(Some(look)) if self.told.get(&(id, number)).is_some_and(|told| told.0 != look_mark(&look)) => answers.cars.push(look),
                Some(_) => self.told.get_mut(&(id, number)).into_iter().for_each(|told| told.1 = now_ms),
                None => _ = self.told.remove(&(id, number)),
            }
        }
        answers
    }

    /// They went out to guest `id`, or did not, the session being in use: then they are due again.
    fn went_out(&mut self, id: u32, looks: &[crate::coop::CarLook], did: bool, now_ms: u64) {
        for look in looks {
            if !did {
                self.due.push_front((id, LookOf::itself(look.net_id), 0));
                continue;
            }
            let mark = look_mark(look);
            let was = self.told.insert((id, look.net_id), (mark, now_ms));
            if was.is_some_and(|was| was.0 != mark) {
                self.twice.retain(|one| (one.1, one.2) != (id, look.net_id));
                self.twice.extend(SAID_TWICE_AFTER_MS.map(|after| (now_ms + after, id, look.net_id)));
            }
            (self.said, self.items, self.most) = (self.said + 1, self.items + look.items.len(), self.most.max(look.items.len()));
            self.nothing += usize::from(look.items.is_empty());
        }
    }

    /// The same of its people.
    fn clothes_went_out(&mut self, id: u32, people: &[Clothes], did: bool) {
        for one in people {
            if !did {
                self.due.push_front((id, LookOf { net_id: one.net_id, seat: one.seat }, 0));
                continue;
            }
            (self.people, self.pieces) = (self.people + usize::from(!one.pieces.is_empty()), self.pieces + one.pieces.len());
        }
    }

    /// A line every ten seconds.
    fn say(&mut self, now_ms: u64) {
        if self.said + self.people == 0 || now_ms.saturating_sub(self.said_ms) < WORLD_SAID_MS {
            return;
        }
        tracing::info!(
            "online, what this game's vehicles look like: {} said, with {} items each ({} at most), {} of them with none; {} \
             were asked for again, {} wait; of {} people an outfit put together, of {} pieces each, {} not with all its lists; \
             {} us an update at most",
            self.said, self.items / self.said.max(1), self.most, self.nothing, self.again, self.due.len(), self.people,
            self.pieces / self.people.max(1), self.cut, self.took_us,
        );
        (self.said_ms, self.said, self.items, self.most) = (now_ms, 0, 0, 0);
        (self.nothing, self.again, self.people, self.pieces, self.cut, self.took_us) = (0, 0, 0, 0, 0, 0);
    }
}

/// At each update of a host's: the guests that asked are told what this game's vehicles look like; whom they have to do with
/// is held; and what the people around wear is counted.
fn step_what_they_look_like(base: u64, rvas: &RvaTable, host: [f32; 3]) {
    let now_ms = hook_monotonic_ms();
    hold_for_the_guests(base, rvas, host);
    if crate::coop::leonida_clothes_are_told() {
        say_what_they_wear(base, rvas, now_ms);
    }
    if !crate::coop::leonida_looks_are_told() && !crate::coop::leonida_clothes_are_told() {
        return;
    }
    let began = Instant::now();
    let mut told = LOOKS_TOLD.lock().unwrap_or_else(|e| e.into_inner());
    let told = told.get_or_insert_default();
    let guests = crate::coop::leonida_who_takes_looks();
    told.told.retain(|who, _| guests.iter().any(|g| g.0 == who.0));
    told.due.retain(|due| guests.iter().any(|g| g.0 == due.0));
    told.twice.retain(|one| guests.iter().any(|g| g.0 == one.1));
    for (id, asked) in guests {
        told.asked(id, &asked);
        told.who_is_back(id, now_ms);
        let answers = told.answers(base, rvas, id, now_ms, began);
        if !answers.cars.is_empty() {
            let did = crate::coop::leonida_tell_looks(id, &answers.cars).is_some();
            told.went_out(id, &answers.cars, did, now_ms);
        }
        if !answers.people.is_empty() {
            let did = crate::coop::leonida_tell_clothes(id, &answers.people).is_some();
            told.clothes_went_out(id, &answers.people, did);
        }
    }
    told.took_us = told.took_us.max(began.elapsed().as_micros());
    told.say(now_ms);
}

// ---- A guest's side ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wears {
    /// What the title gave it.
    Whatever,
    /// The host's look was asked of the title, which has not seen to it yet.
    Asked,
    /// It is as the title has it for good.
    Done,
}

/// One of the host's vehicles here.
#[derive(Clone, Copy, Debug)]
struct Dressed {
    number: u32,
    net_id: u32,
    /// It was all there at an update before.
    whole: bool,
    /// How often it was looked at in vain since there was work with it.
    waits: u32,
    /// [`look_mark`] of the look it has or was asked to have.
    mark: u64,
    wears: Wears,
    since_ms: u64,
    asked_ms: u64,
    times: u8,
    /// Items of the host's that this game did not put on, and whether its first colour is read as at the host's.
    lacks: u16,
    same_paint: bool,
    has_plate: bool,
    /// It stands for a friend's own vehicle, and none of the host's streets.
    friends: bool,
}

impl Dressed {
    fn new(number: u32, net_id: u32, friends: bool, since_ms: u64) -> Self {
        Self {
            number,
            net_id,
            whole: false,
            waits: 0,
            mark: 0,
            wears: Wears::Whatever,
            since_ms,
            asked_ms: 0,
            times: 0,
            lacks: 0,
            same_paint: false,
            has_plate: false,
            friends,
        }
    }
}

#[derive(Debug, Default)]
struct Wardrobe {
    all: std::collections::BTreeMap<u64, Dressed>,
    /// When each of the host's was asked for last, by its number.
    asked: std::collections::BTreeMap<u32, u64>,
    turn: u32,
    /// The kits of each model, by the title's list of its presets.
    kits: Option<std::collections::BTreeSet<(u64, u32)>>,
    said_ms: u64,
    cars: usize,
    put: usize,
    off: usize,
    took_us: u128,
    takes: LookTakes,
    one_us: f32,
    waited_ms: Vec<u64>,
}

static WARDROBE: Mutex<Option<Wardrobe>> = Mutex::new(None);

/// The session is over.
pub(crate) fn leonida_forget_looks() {
    *WARDROBE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *LOOKS_TOLD.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// One of the host's was just made here, in whatever the title gives it: it is not seen before it has the host's look, if this
/// host says it.
fn waits_for_its_look(base: u64, rvas: &RvaTable, veh: u64) {
    if crate::coop::leonida_host_tells_looks() && LookCalls::of(base, rvas).is_some() {
        made_unpainted(base, rvas, veh);
    }
}

impl Wardrobe {
    /// Asks for what was not heard, the nearest first, whether it is made here yet or not.
    fn ask(&mut self, slots: &[CoopWorldSyncSlot], player: [f32; 3], now_ms: u64) {
        let was_asked = |id: u32| self.asked.get(&id).is_some_and(|ms| now_ms.saturating_sub(*ms) < LOOK_ASKED_AGAIN_MS);
        let mut unsaid: Vec<(f32, u32)> = slots
            .iter()
            .filter(|s| s.is_veh && !s.is_mission && !was_asked(s.net_id) && crate::coop::leonida_look_of_car(s.net_id).is_none())
            .map(|s| (on_the_map(s.target_pos, player), s.net_id))
            .collect();
        if unsaid.is_empty() {
            return;
        }
        unsaid.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.asked.retain(|_, ms| now_ms.saturating_sub(*ms) < LOOK_ASKED_AGAIN_MS);
        self.asked.extend(unsaid.iter().map(|one| (one.1, now_ms)));
        crate::coop::leonida_ask_looks(unsaid.into_iter().map(|one| LookOf::itself(one.1)));
    }

    /// Whether `kit` is one of that model's: a kit of another's has other parts.
    fn is_a_kit_of(&self, model: u64, kit: u32) -> bool {
        self.kits.as_ref().is_some_and(|kits| kits.contains(&(model, kit)))
    }

    /// Asks the title to give `veh`, whose `part` it is, that look. How many items are put on and taken off; `None`: it is not
    /// ready for any, and there is time to `wait`.
    fn put_on(&self, base: u64, rvas: &RvaTable, (veh, part): (u64, u64), look: &crate::coop::CarLook, wait: bool) -> Option<(usize, usize)> {
        let calls = LookCalls::of(base, rvas).filter(|_| title_has_lists(base, rvas))?;
        let has = items_on(rvas, part).filter(|_| !wait || is_settled(part))?;
        let mut changes = (0, 0);
        // (Nothing was said of what is on it: it stays as it is.)
        if !look.items.is_empty() {
            if look.kit != 0
                && look.kit != kit_of(rvas, part)
                && self.is_a_kit_of(look.model, look.kit)
            {
                (calls.kit)(part, look.kit);
            }
            let [wanted, had] = [&look.items, &has].map(|of| of.iter().copied().collect::<std::collections::BTreeSet<u32>>());
            for item in has.iter().filter(|item| !wanted.contains(*item)) {
                (calls.off)(part, *item, 0);
                changes.1 += 1;
            }
            for item in look.items.iter().filter(|item| !had.contains(*item)) {
                (calls.on)(part, *item);
                changes.0 += 1;
            }
        }
        if look.combo != 0xFF {
            let seeded = trainer::safe_read::<u32>((part + SEED) as usize) != Some(look.seed)
                && trainer::safe_write::<u32>((part + SEED) as usize, look.seed);
            if trainer::safe_read::<u8>((part + COMBO) as usize) != Some(look.combo) {
                (calls.combo)(veh, look.combo);
            }
            if seeded || changes != (0, 0) {
                (calls.paint)(veh);
            }
        }
        if let (Some(to), Some(is), Some(dirt)) = (look.dirt, dirt_on(base, rvas, veh), dirt_part(base, rvas, veh))
            && to.abs_diff(is) >= DIRT_STEP
            && rvas.fn_set_veh_dirt_level != 0
        {
            // SAFETY: the title's own call for a part that is that vehicle's, as `apply_vehicle_dirt_level` makes it.
            let set: extern "system" fn(u64, f32, u32, u32, u8, u64) =
                unsafe { std::mem::transmute((base + rvas.fn_set_veh_dirt_level) as usize) };
            set(dirt, f32::from(to) / 255.0, 0, 0, 1, 0);
        }
        Some(changes)
    }

    /// The title has seen to it: painted, and compared with what the host said. How many items it lacks.
    fn look_it_over(&self, base: u64, rvas: &RvaTable, veh: u64, number: u32, look: &crate::coop::CarLook) -> (u16, bool) {
        let _ = commit_vehicle_color_state_to_shader(base, rvas, veh, number);
        let has = item_part(base, rvas, veh).and_then(|part| items_on(rvas, part)).unwrap_or_default();
        let lacks = look.items.iter().filter(|item| !has.contains(item)).count();
        (lacks as u16, read_vehicle_primary_rgb_2tier(base, rvas, veh) == look.paint)
    }

    /// One goes on with it: `veh` here stands for `net_id` of the host's, or for the vehicle of that player's, of `model`.
    /// Whether that was any work. Nothing is asked of the title for one that is not all there, or was not before this update.
    fn goes_on(&mut self, base: u64, rvas: &RvaTable, (veh, net_id, model): (u64, u32, u64), friends: bool, now_ms: u64) -> bool {
        let number = entity_number(rvas, veh);
        let same = |d: &Dressed| (d.number, d.net_id, d.friends) == (number, net_id, friends);
        let mut one = self.all.get(&veh).copied().filter(same).unwrap_or(Dressed::new(number, net_id, friends, now_ms));
        let parts = friends_parts(base, rvas, veh);
        if parts == FriendsParts::Never && was_taken(rvas, veh) {
            has_its_paint(veh);
            self.all.insert(veh, Dressed { wears: Wears::Done, has_plate: true, ..one });
            return false;
        }
        let look = if friends { crate::coop::leonida_look_of_theirs(net_id) } else { crate::coop::leonida_look_of_car(net_id) };
        let Some(look) = look.filter(|look| look.model == model) else {
            self.all.insert(veh, one);
            return false;
        };
        let mark = look_mark(&look);
        if one.mark != mark {
            if one.mark != 0 {
                if one.asked_ms != 0 && now_ms.saturating_sub(one.asked_ms) < ANOTHER_LOOK_MS {
                    self.all.insert(veh, one);
                    return false;
                }
                // (The title is waited for as with one just made: it may be at the look before still.)
                one.since_ms = now_ms;
            }
            (one.mark, one.wears, one.times, one.has_plate) = (mark, Wears::Whatever, 0, false);
        }
        // (Nothing is known of how it looks there; or it is a vehicle of this game's own world, that a player had, and is as it
        // was.)
        let unknown = look.items.is_empty() && look.combo == 0xFF;
        if one.wears == Wears::Whatever && (unknown || one.times == 0 && !made_here(rvas, veh)) {
            if unknown {
                has_its_paint(veh);
            }
            one.wears = Wears::Done;
            self.all.insert(veh, one);
            return true;
        }
        let part = can_be_dressed(base, rvas, veh, number);
        let was_whole = std::mem::replace(&mut one.whole, part.is_some());
        let Some(part) = part.filter(|_| was_whole) else {
            self.all.insert(veh, one);
            return false;
        };
        self.kits.get_or_insert_with(|| kits_of_models(base, rvas));
        let mut worked = true;
        match one.wears {
            // (What the title gave it is to be known before.)
            Wears::Whatever if parts != FriendsParts::GoOn => worked = false,
            Wears::Whatever => match self.put_on(base, rvas, (veh, part), &look, now_ms.saturating_sub(one.since_ms) < TITLE_SEES_WITHIN_MS) {
                Some((on, off)) => {
                    (one.wears, one.asked_ms, one.times) = (Wears::Asked, now_ms, one.times + 1);
                    (self.cars, self.put, self.off) = (self.cars + usize::from(one.times == 1), self.put + on, self.off + off);
                }
                None => worked = false,
            },
            Wears::Asked => {
                if is_settled(part) || now_ms.saturating_sub(one.asked_ms) >= PUT_ON_WITHIN_MS {
                    (one.lacks, one.same_paint) = self.look_it_over(base, rvas, veh, number, &look);
                    has_its_paint(veh);
                    if one.times == 1 {
                        self.waited_ms.push(now_ms.saturating_sub(one.since_ms));
                    }
                    one.wears = if one.lacks == 0 || one.times >= PUT_ON_TIMES { Wears::Done } else { Wears::Whatever };
                } else {
                    worked = false;
                }
            }
            Wears::Done => {
                let text = std::str::from_utf8(&look.plate).unwrap_or_default().trim_end_matches('\0');
                if !one.has_plate && !text.is_empty() && read_veh_plate_8(base, rvas, veh) != look.plate {
                    let _ = apply_vehicle_plate_text_on(base, rvas, veh, text);
                }
                one.has_plate = true;
            }
        }
        self.all.insert(veh, one);
        worked
    }

    fn say(&mut self, slots: &[CoopWorldSyncSlot], now_ms: u64) {
        if now_ms.saturating_sub(self.said_ms) < WORLD_SAID_MS || self.all.is_empty() {
            return;
        }
        let here: Vec<&Dressed> = slots.iter().filter(|s| s.is_veh && s.ent_ptr > 0x10000).filter_map(|s| self.all.get(&s.ent_ptr)).collect();
        let done: Vec<&&Dressed> = here.iter().filter(|d| d.wears == Wears::Done && d.times > 0).collect();
        let unsaid = here.iter().filter(|d| d.mark == 0).count();
        let (lacking, lacks) = done.iter().fold((0, 0), |n, d| (n.0 + usize::from(d.lacks > 0), n.1 + usize::from(d.lacks)));
        self.waited_ms.sort_unstable();
        let median = self.waited_ms.get(self.waited_ms.len() / 2).copied().unwrap_or(0);
        tracing::info!(
            "online, the host's vehicles in the host's look: {} of {} here, {unsaid} not said yet; the first colour is read as \
             there on {}; {lacking} lack {lacks} items; {} items put on and {} taken off in {} vehicles, {median} ms after they \
             were made ({} at most); {} us an update at most, {:.0} for one vehicle",
            done.len(), here.len(), done.iter().filter(|d| d.same_paint).count(), self.put, self.off, self.cars,
            self.waited_ms.last().copied().unwrap_or(0), self.took_us, self.one_us,
        );
        (self.said_ms, self.cars, self.put, self.off, self.took_us, self.one_us) = (now_ms, 0, 0, 0, 0, 0.0);
        self.waited_ms.clear();
    }
}

/// What this player's own vehicle looks like goes to the others: `None` while they are in none.
fn say_own_look(base: u64, rvas: &RvaTable, own: Option<(u64, u64)>) {
    let Some((veh, model)) = own.filter(|(_, model)| *model != 0 && crate::coop::leonida_looks_are_told()) else {
        crate::coop::leonida_say_own_look(None);
        return;
    };
    // (While the title is at it, the last word counts.)
    if let Some(look) = look_of_vehicle(base, rvas, veh, 0, model, true) {
        crate::coop::leonida_say_own_look(Some(look));
    }
}

/// `veh`, made here for player `peer`'s vehicle of `model`, gets the look they say it has: whether it has it. `None`: their
/// game does not say it, or it is a vehicle of this world, which keeps its own ([`keeps_its_look`]).
fn dress_a_friends(base: u64, rvas: &RvaTable, peer: u32, veh: u64, model: u64) -> Option<bool> {
    if was_taken(rvas, veh) {
        return Some(false);
    }
    crate::coop::leonida_look_of_theirs(peer).filter(|look| look.model == model && !look.items.is_empty())?;
    let mut all = WARDROBE.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_default();
    all.all.retain(|veh, d| !d.friends || still_stands(base, rvas, *veh, d.number));
    let known = all.all.get(&veh).is_some_and(|d| d.friends && d.net_id == peer && d.number == entity_number(rvas, veh));
    if !known && !made_here(rvas, veh) {
        return None;
    }
    all.goes_on(base, rvas, (veh, peer, model), true, hook_monotonic_ms());
    Some(all.all.get(&veh).is_some_and(|d| d.wears == Wears::Done))
}

/// Whether a vehicle a friend is in here is one of this world, whosever it is, or one this player took: nothing is put on it
/// by the friend's word. It was repainted in what their copy of it was read as, with their list of parts and their plate, and
/// went into this player's garage so: their own at once, one of the traffic as soon as they took it back.
fn keeps_its_look(rvas: &RvaTable, veh: u64) -> bool {
    !made_here(rvas, veh) || was_taken(rvas, veh)
}

/// Of what the engine says of a vehicle's look, that which is no item: the light under it.
fn light_under_it(bag: &crate::coop::BagKind) -> crate::coop::BagKind {
    let mut bag = bag.clone();
    if let crate::coop::BagKind::VehicleAppearance {
        primary_rgb, secondary_rgb, pearl_rgb, wheel_rgb, plate, mod_kit, mods, custom_paint_flags, ..
    } = &mut bag
    {
        [primary_rgb, secondary_rgb, pearl_rgb, wheel_rgb].into_iter().for_each(|rgb| *rgb = [0; 3]);
        (*plate, *mod_kit) = (Default::default(), 0);
        mods.clear();
        *custom_paint_flags &= crate::coop::VEH_CUSTOM_PAINT_NEON;
    }
    bag
}

/// At each update of a guest's: the host's vehicles here get the looks the host said, the nearest first, as many as there is
/// time for, and what was not said is asked for. `mine`: this player's vehicle, and the last one: those are left as they are.
fn dress_the_hosts_cars(base: u64, rvas: &RvaTable, slots: &[CoopWorldSyncSlot], player: [f32; 3], mine: [u64; 2]) {
    if !crate::coop::leonida_named_by_the_host() || !crate::coop::leonida_looks_are_told() {
        return;
    }
    let (now_ms, began) = (hook_monotonic_ms(), Instant::now());
    let mut all = WARDROBE.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_default();
    all.turn = all.turn.wrapping_add(1);
    let turn = all.turn;
    if turn % 16 == 0 {
        let there: std::collections::BTreeSet<u64> = slots.iter().filter(|s| s.is_veh).map(|s| s.ent_ptr).collect();
        all.all.retain(|veh, d| d.friends || there.contains(veh));
    }
    if turn % 3 == 0 {
        all.ask(slots, player, now_ms);
    }
    let mut due: Vec<(u32, f32, usize)> = Vec::new();
    for (i, s) in slots.iter().enumerate().filter(|(_, s)| s.is_veh && s.ent_ptr > 0x10000 && !mine.contains(&s.ent_ptr)) {
        let away = || on_the_map(s.target_pos, player);
        let known = all.all.get(&s.ent_ptr);
        let is_due = match known {
            // (One that is done is looked at now and then: the host may have it sprayed.)
            Some(d) if d.wears == Wears::Done => {
                s.net_id.wrapping_add(turn) % 64 == 0 && (d.has_plate || away() < PLATE_READ_M || crate::coop::leonida_look_of_car(s.net_id).is_some_and(|look| look_mark(&look) != d.mark))
            }
            _ => true,
        };
        if is_due {
            due.push((known.map_or(0, |d| d.waits / IN_VAIN), away(), i));
        }
    }
    // (Those that wait, for the host's word or for the title, do not take the time of the others for ever.)
    due.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut worked = 0;
    for (n, (.., i)) in due.into_iter().enumerate() {
        if worked >= DRESSED_AT_ONCE || !all.takes.has_time(began, n == 0, DRESSED_US) {
            break;
        }
        let (s, one) = (&slots[i], Instant::now());
        let did = all.goes_on(base, rvas, (s.ent_ptr, s.net_id, s.model_hash), false, now_ms);
        if did {
            worked += 1;
            all.takes.took(one);
            all.one_us = all.one_us.max(one.elapsed().as_secs_f32() * 1e6);
        }
        if let Some(d) = all.all.get_mut(&s.ent_ptr) {
            d.waits = if did { 0 } else { d.waits + 1 };
        }
    }
    all.took_us = all.took_us.max(began.elapsed().as_micros());
    all.say(slots, now_ms);
}

#[cfg(test)]
mod leonida_dress_tests {
    use super::fake_title::{self, BASE, Kind, Title, title};
    use super::*;
    use crate::coop::CarLook;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];
    const MODEL: u64 = 0xCA2;
    /// An item no game has; and of the others, the first byte is what sort it is: one of each is on a vehicle.
    const UNKNOWN: u32 = 0xDEAD_BEEF;

    /// The parts of the tests' vehicles, by their numbers.
    static PARTS: Mutex<std::collections::BTreeMap<u32, u64>> = Mutex::new(std::collections::BTreeMap::new());
    static PAINTED: AtomicU32 = AtomicU32::new(0);

    fn put<T: Copy>(at: u64, off: u64, what: T) {
        assert!(trainer::safe_write::<T>((at + off) as usize, what));
    }

    fn get<T: Copy>(at: u64, off: u64) -> T {
        trainer::safe_read::<T>((at + off) as usize).expect("memory of the tests")
    }

    /// An item of the title's: only its key is looked at.
    fn item(key: u32) -> u64 {
        let one: &'static mut [u32; 16] = Box::leak(Box::new([0; 16]));
        one[8] = key;
        one.as_ptr() as u64
    }

    fn set_items(part: u64, keys: &[u32]) {
        let list: &'static [u64] = Box::leak(keys.iter().map(|key| item(*key)).collect::<Vec<u64>>().into_boxed_slice());
        put(part, 0x304, keys.len() as u32);
        put(part, 0x308, list.as_ptr() as u64);
    }

    /// Gives a vehicle its part, with what is on it.
    fn give_part(veh: u64, keys: &[u32], seed: u32, combo: u8) -> u64 {
        let part = Box::leak(Box::new([0u64; 0xA0])).as_ptr() as u64;
        put(part, ITEMS_OF, veh | 3);
        for wait in ITEMS_WAIT {
            put(part, wait, Box::leak(Box::new([0u64; 260])).as_ptr() as u64);
        }
        put(part, 0x2E0, 7u32);
        put(part, SEED, seed);
        put(part, COMBO, combo);
        set_items(part, keys);
        PARTS.lock().unwrap().insert(fake_title::number(veh), part);
        part
    }

    extern "system" fn part_of(number: u32) -> u64 {
        PARTS.lock().unwrap().get(&number).copied().unwrap_or(0)
    }

    fn wait(part: u64, list: usize, key: u32) {
        let queue: u64 = get(part, ITEMS_WAIT[list]);
        let n: u32 = get(queue, HOW_MANY_WAIT);
        put(queue, 0x10 + 4 * u64::from(n), key);
        put(queue, HOW_MANY_WAIT, n + 1);
    }

    extern "system" fn on(part: u64, key: u32) {
        assert!(part > 0x10000, "the title follows it without looking");
        if key != UNKNOWN {
            wait(part, 0, key);
        }
    }

    extern "system" fn off(part: u64, key: u32, _: u8) {
        assert!(part > 0x10000, "the title follows it without looking");
        wait(part, 1, key);
    }

    extern "system" fn kit(part: u64, kit: u32) {
        put(part, 0x2E0, kit);
    }

    extern "system" fn combo(veh: u64, to: u8) {
        assert!(dirt_of(fake_title::number(veh)) != 0 && read_entity_model_hash64(veh) != 0, "the title follows both without looking");
        put(part_of(fake_title::number(veh)), COMBO, to);
    }

    /// The numbers of the vehicles whose part with their dirt is not there.
    static NO_DIRT: Mutex<Vec<u32>> = Mutex::new(Vec::new());

    extern "system" fn dirt_of(number: u32) -> u64 {
        static DIRT_PART: [u64; 32] = [0; 32];
        if NO_DIRT.lock().unwrap().contains(&number) { 0 } else { DIRT_PART.as_ptr() as u64 }
    }

    extern "system" fn paint(_: u64) {
        PAINTED.fetch_add(1, Ordering::SeqCst);
    }

    /// The title's next look at its vehicles: what waits is put on, in place of what was there of its sort, and taken off.
    fn the_title_sees_to_it() {
        for part in PARTS.lock().unwrap().values().copied() {
            let mut keys = items_on(&RvaTable::default(), part).unwrap();
            for (list, at) in ITEMS_WAIT.into_iter().enumerate().rev() {
                let queue: u64 = get(part, at);
                for i in 0..get::<u32>(queue, HOW_MANY_WAIT) {
                    let key: u32 = get(queue, 0x10 + 4 * u64::from(i));
                    keys.retain(|has| if list == 0 { has >> 8 != key >> 8 } else { *has != key });
                    if list == 0 {
                        keys.push(key);
                    }
                }
                put(queue, HOW_MANY_WAIT, 0u32);
            }
            set_items(part, &keys);
        }
    }

    fn street() -> Title {
        let mut t = title();
        for (key, call) in [
            (&PART_OF, part_of as *const ()),
            (&PUT_ON, on as *const ()),
            (&TAKE_OFF, off as *const ()),
            (&SET_KIT, kit as *const ()),
            (&SET_COMBO, combo as *const ()),
            (&PAINT_ANEW, paint as *const ()),
        ] {
            t.table.leonida_set_rva(key.name, call as u64 - BASE);
        }
        t.table.fn_get_veh_dirt_comp = dirt_of as *const () as u64 - BASE;
        PARTS.lock().unwrap().clear();
        NO_DIRT.lock().unwrap().clear();
        fresh_cars().clear();
        leonida_forget_looks();
        crate::coop::leonida_forget_looks_for_tests();
        crate::coop::leonida_the_hosts_streets_for_tests(true);
        crate::coop::leonida_named_for_tests(&[], &[]);
        t
    }

    fn over() {
        crate::coop::leonida_the_hosts_streets_for_tests(false);
        crate::coop::leonida_forget_named_for_tests();
        crate::coop::leonida_forget_looks_for_tests();
        leonida_forget_looks();
        fresh_cars().clear();
    }

    /// A car the title made here for the host's `net_id`, as far away as said, hidden as it is when it arrives.
    fn car(t: &Title, net_id: u32, away: f32) -> CoopWorldSyncSlot {
        let at = [HERE[0] + away, HERE[1], HERE[2]];
        let mut slot = leonida_streets_tests::slot(net_id, at);
        slot.ent_ptr = t.make(Kind::Vehicle, at);
        fake_title::set_model(slot.ent_ptr, MODEL);
        note_made(&t.table, slot.ent_ptr);
        waits_for_its_look(BASE, &t.table, slot.ent_ptr);
        slot
    }

    fn look(net_id: u32, items: &[u32]) -> CarLook {
        CarLook { net_id, model: MODEL, kit: 7, seed: 4_711, combo: 5, items: items.to_vec(), ..CarLook::default() }
    }

    fn worn(veh: u64) -> Vec<u32> {
        let mut has = items_on(&RvaTable::default(), part_of(fake_title::number(veh))).unwrap();
        has.sort_unstable();
        has
    }

    fn update(t: &Title, slots: &[CoopWorldSyncSlot]) {
        the_title_sees_to_it();
        dress_the_hosts_cars(BASE, &t.table, slots, HERE, [0; 2]);
        step_fresh(BASE, &t.table);
    }

    /// The host's car as it is read there is, item by item, the one the guest sees; and it is not seen before.
    #[test]
    fn a_car_looks_as_it_does_at_the_hosts() {
        let t = street();
        let theirs = t.make(Kind::Vehicle, HERE);
        let items = [0x101, 0x203, 0x305, 0x4FF, 0x512];
        give_part(theirs, &items, 4_711, 5);
        let said = look_of_vehicle(BASE, &t.table, theirs, 9, MODEL, true).unwrap();
        assert_eq!((said.items.as_slice(), said.kit, said.seed, said.combo), (&items[..], 7, 4_711, 5));
        crate::coop::leonida_look_for_tests(said);
        let slots = [car(&t, 9, 10.0)];
        let mine = slots[0].ent_ptr;
        assert!(is_unpainted(mine) && !fake_title::is_there_for_all(mine)[1]);
        // The title has not given it the part yet: nothing is asked.
        (0..5).for_each(|_| update(&t, &slots));
        assert!(!fake_title::is_there_for_all(mine)[1], "it is not seen in whatever it has");
        let part = give_part(mine, &[0x102, 0x203, 0x601, 0x4FF], 99, 1);
        (0..5).for_each(|_| update(&t, &slots));
        assert_eq!(worn(mine), items);
        assert_eq!((get::<u32>(part, SEED), get::<u8>(part, COMBO)), (4_711, 5));
        assert!(!is_unpainted(mine) && fake_title::is_there_for_all(mine)[1], "seen, as it is there");
        // It is done: nothing is asked of the title any more.
        let asked = PAINTED.load(Ordering::SeqCst);
        (0..200).for_each(|_| update(&t, &slots));
        assert_eq!(PAINTED.load(Ordering::SeqCst), asked);
        // The host has it sprayed: not at once after the last look, and not while the title is at that one.
        crate::coop::leonida_look_for_tests(look(9, &[0x133, 0x203, 0x305, 0x4FF, 0x512]));
        (0..70).for_each(|_| update(&t, &slots));
        assert_eq!(worn(mine), items, "it had another one just now");
        let long_ago = |veh: u64| {
            let mut all = WARDROBE.lock().unwrap();
            let one = all.as_mut().unwrap().all.get_mut(&veh).unwrap();
            (one.asked_ms, one.since_ms) = (0, 0);
        };
        long_ago(mine);
        wait(part, 0, 0x612);
        (0..70).for_each(|_| dress_the_hosts_cars(BASE, &t.table, &slots, HERE, [0; 2]));
        assert_eq!(get::<u32>(get(part, ITEMS_WAIT[0]), HOW_MANY_WAIT), 1, "the title is not through yet");
        the_title_sees_to_it();
        (0..70).for_each(|_| update(&t, &slots));
        assert_eq!(worn(mine), [0x133, 0x203, 0x305, 0x4FF, 0x512]);
        over();
    }

    /// The title has so many lists of what waits, for all its vehicles: with none left it stops the game.
    #[test]
    fn nothing_is_asked_of_a_title_that_has_no_more_lists() {
        let mut t = street();
        let store: &'static mut [u32; 8] = Box::leak(Box::new([0; 8]));
        let at = Box::leak(Box::new(store.as_mut_ptr() as u64)) as *const u64 as u64;
        t.table.leonida_set_rva("veh_mod_lists", at.wrapping_sub(BASE));
        let store = store.as_ptr() as u64;
        let lists = |in_use: u32| (put(store, LISTS_MOST, 512u32), put(store, LISTS_IN_USE, in_use));
        crate::coop::leonida_look_for_tests(look(1, &[0x101]));
        let slots = [car(&t, 1, 5.0)];
        give_part(slots[0].ent_ptr, &[0x103], 1, 1);
        lists(400);
        (0..40).for_each(|_| update(&t, &slots));
        assert_eq!(worn(slots[0].ent_ptr), [0x103]);
        lists(300);
        (0..40).for_each(|_| update(&t, &slots));
        assert_eq!(worn(slots[0].ent_ptr), [0x101]);
        over();
    }

    /// Sixty cars at once: a few at each update, those nearest first, and all of them in a second.
    #[test]
    fn a_street_is_dressed_a_few_at_a_time_and_the_nearest_first() {
        let t = street();
        (1..=60).for_each(|id| crate::coop::leonida_look_for_tests(look(id, &[0x101, 0x202])));
        let slots: Vec<_> = (1..=60).rev().map(|id| car(&t, id, 2.0 * id as f32)).collect();
        slots.iter().for_each(|s| _ = give_part(s.ent_ptr, &[0x103, 0x202], 1, 1));
        let done = || slots.iter().filter(|s| worn(s.ent_ptr) == [0x101, 0x202]).map(|s| s.net_id).collect::<Vec<_>>();
        // (Each is to be all there at two updates in a row.)
        let first = (0..60).find_map(|_| {
            update(&t, &slots);
            the_title_sees_to_it();
            Some(done()).filter(|done| !done.is_empty())
        });
        let first = first.expect("the nearest are dressed soon");
        assert!((1..=DRESSED_AT_ONCE).contains(&first.len()) && first.iter().all(|id| *id <= first.len() as u32), "{first:?}");
        // (Each is work twice: it is asked for, and looked over.)
        (0..60 * 4).for_each(|_| update(&t, &slots));
        assert_eq!(done().len(), 60);
        assert!(slots.iter().all(|s| !is_unpainted(s.ent_ptr)));
        over();
    }

    /// An item this game does not have is left out, and not asked for without end; and nothing is put on a car of another
    /// model, whose number the host's list has by now, nor on one of this game's own world.
    #[test]
    fn what_this_game_does_not_have_is_left_out() {
        let t = street();
        crate::coop::leonida_look_for_tests(look(1, &[0x101, UNKNOWN]));
        crate::coop::leonida_look_for_tests(CarLook { model: MODEL + 1, ..look(2, &[0x101]) });
        crate::coop::leonida_look_for_tests(look(3, &[0x101]));
        let slots = [car(&t, 1, 5.0), car(&t, 2, 6.0), car(&t, 3, 7.0)];
        slots.iter().for_each(|s| _ = give_part(s.ent_ptr, &[0x103], 1, 1));
        MADE_HERE.lock().unwrap().retain(|made| made.0 != slots[2].ent_ptr);
        let before = PAINTED.load(Ordering::SeqCst);
        (0..200).for_each(|_| update(&t, &slots));
        assert_eq!(slots.each_ref().map(|s| worn(s.ent_ptr)), [vec![0x101], vec![0x103], vec![0x103]]);
        assert!(PAINTED.load(Ordering::SeqCst) - before <= u32::from(PUT_ON_TIMES));
        let all = WARDROBE.lock().unwrap();
        let one = all.as_ref().unwrap().all[&slots[0].ent_ptr];
        assert!((one.lacks, one.wears) == (1, Wears::Done), "{one:?}");
        drop(all);
        over();
    }

    /// The title is still making one, has begun to take it away, or has not given it a part that its own calls follow without a
    /// look: nothing is asked for it, and it is dressed at the updates after it is all there.
    #[test]
    fn one_that_is_not_all_there_is_left_alone() {
        let t = street();
        for id in 1..=6 {
            crate::coop::leonida_look_for_tests(CarLook { kit: 9, ..look(id, &[0x101]) });
        }
        let slots: Vec<_> = (1..=6).map(|id| car(&t, id, 5.0 * id as f32)).collect();
        let ptr = |i: usize| slots[i].ent_ptr;
        slots.iter().for_each(|s| _ = give_part(s.ent_ptr, &[0x103], 1, 1));
        fake_title::set_model(ptr(0), 0);
        fake_title::take_parts(ptr(1));
        fake_title::mark_going(ptr(2));
        NO_DIRT.lock().unwrap().push(fake_title::number(ptr(3)));
        let part = PARTS.lock().unwrap().remove(&fake_title::number(ptr(4))).unwrap();
        let before = PAINTED.load(Ordering::SeqCst);
        (0..40).for_each(|_| update(&t, &slots));
        assert_eq!(PAINTED.load(Ordering::SeqCst) - before, 1, "one of the six is all there");
        assert_eq!(worn(ptr(5)), [0x101]);
        PARTS.lock().unwrap().insert(fake_title::number(ptr(4)), part);
        fake_title::set_model(ptr(0), MODEL);
        NO_DIRT.lock().unwrap().clear();
        update(&t, &slots);
        assert_eq!(PAINTED.load(Ordering::SeqCst) - before, 1, "the title has one update to itself with it");
        (0..40).for_each(|_| update(&t, &slots));
        assert_eq!([0, 1, 2, 3, 4].map(|i| worn(ptr(i))[0]), [0x101, 0x103, 0x103, 0x101, 0x101]);
        // At the host's nothing is read of such a one either.
        let cars = the_hosts(&t, 3);
        cars.iter().for_each(|car| _ = give_part(*car, &[0x100], 1, 1));
        fake_title::mark_going(cars[0]);
        fake_title::set_model(cars[1], 0);
        let mut told = LooksTold::default();
        told.asked(9, &[0, 1, 2].map(|i| LookOf::itself(fake_title::number(cars[i]))));
        let mut said = |ms: u64| (0..5).flat_map(|_| told.answers(BASE, &t.table, 9, ms, Instant::now()).cars).map(|look| look.net_id).collect::<Vec<_>>();
        assert_eq!(said(1_000), [fake_title::number(cars[2])]);
        fake_title::set_model(cars[1], MODEL);
        assert_eq!(said(1_100), [fake_title::number(cars[1])], "once it is all there");
        over();
    }

    /// Before each vehicle it is asked whether there is time for one like the dearest of late; the first is always seen to.
    #[test]
    fn there_is_time_for_one_more_or_there_is_not() {
        let mut takes = LookTakes::default();
        let ago = |us: u64| Instant::now().checked_sub(Duration::from_micros(us)).unwrap();
        assert!(takes.has_time(ago(100), false, 600.0) && !takes.has_time(ago(700), false, 600.0) && takes.has_time(ago(9_000), true, 600.0));
        takes.took(ago(400));
        assert!(!takes.has_time(ago(300), false, 600.0), "it would be over it");
        (0..30).for_each(|_| takes.took(ago(1)));
        assert!(takes.has_time(ago(300), false, 600.0), "one dear vehicle does not count for ever");
    }

    /// What was not heard is asked for, the nearest first, whether it is made already or not; and with a host that never said
    /// a look nothing is hidden for one.
    #[test]
    fn what_was_lost_is_asked_for() {
        let t = street();
        let none = car(&t, 5, 5.0);
        assert!(!is_unpainted(none.ent_ptr));
        crate::coop::leonida_look_for_tests(look(2, &[0x101]));
        let mut slots = [car(&t, 1, 90.0), car(&t, 2, 20.0), car(&t, 3, 30.0)];
        slots[2].ent_ptr = 0;
        (0..16).for_each(|_| update(&t, &slots));
        assert_eq!(crate::coop::leonida_asked_for_tests(), [3, 1].map(LookOf::itself), "once, until it is time to ask again");
        over();
    }

    /// At the host's: what each vehicle looks like is told to who asks, once; again when they ask again, and when it changed.
    #[test]
    fn a_look_is_said_to_who_asks_and_again_when_it_changed() {
        let t = street();
        t.player(HERE);
        let cars = the_hosts(&t, 5);
        // (The third has no such part, as some boats may have none.)
        for (i, car) in cars.iter().enumerate().filter(|(i, _)| *i != 2) {
            give_part(*car, &[0x100 + i as u32], 1, 1);
        }
        let mut told = LooksTold::default();
        let mut step = |asked: &[u32], ms: u64| {
            told.asked(9, &asked.iter().map(|id| LookOf::itself(*id)).collect::<Vec<_>>());
            let mut all = Vec::new();
            // (As many updates as it takes: one of them does what there is time for.)
            for _ in 0..5 {
                let looks = told.answers(BASE, &t.table, 9, ms, Instant::now()).cars;
                told.went_out(9, &looks, true, ms);
                all.extend(looks);
            }
            all.iter().map(|look| (look.net_id, look.items.clone())).collect::<Vec<_>>()
        };
        let number = |i: usize| fake_title::number(cars[i]);
        let of = |i: usize, items: &[u32]| (number(i), items.to_vec());
        assert!(step(&[], 1_000).is_empty());
        let all = [of(3, &[0x103]), of(0, &[0x100]), of(1, &[0x101]), of(2, &[]), of(4, &[0x104])];
        assert_eq!(step(&[number(3), number(0), number(1), number(2), number(4), 5_555], 1_000), all);
        assert!(step(&[], 1_100).is_empty());
        assert_eq!(step(&[number(3)], 1_200), [of(3, &[0x103])], "it was lost on the way");
        set_items(part_of(number(1)), &[0x177]);
        assert!(step(&[], 5_000).is_empty(), "it is not read all the time");
        assert_eq!(step(&[], 1_200 + LOOK_AGAIN_MS), [of(1, &[0x177])]);
        // They ask for none they have a word on, and that one may be lost: it is said twice more, and no oftener.
        assert!(step(&[], 11_400).is_empty());
        assert_eq!([step(&[], 11_450), step(&[], 12_199), step(&[], 12_200)], [vec![of(1, &[0x177])], vec![], vec![of(1, &[0x177])]]);
        assert!(step(&[], 13_000).is_empty());
        // One the title is at: said once that is over, and one it never sees to as it is.
        wait(part_of(number(0)), 0, 0x155);
        assert!(step(&[number(0)], 14_000).is_empty());
        the_title_sees_to_it();
        assert_eq!(step(&[], 14_100), [of(0, &[0x155])]);
        wait(part_of(number(0)), 0, 0x166);
        assert!(step(&[number(0)], 40_000).is_empty());
        assert_eq!(step(&[], 40_000 + TITLE_SEES_WITHIN_MS), [of(0, &[0x155])]);
        // The session was in use, and nothing went out: it is due again. And one that is gone is not.
        told.asked(9, &[LookOf::itself(number(3))]);
        let looks = told.answers(BASE, &t.table, 9, 50_000, Instant::now()).cars;
        told.went_out(9, &looks, false, 50_000);
        assert_eq!(told.answers(BASE, &t.table, 9, 50_030, Instant::now()).cars, looks);
        fake_title::remove(cars[4]);
        told.asked(9, &[LookOf::itself(number(4))]);
        assert!(told.answers(BASE, &t.table, 9, 50_060, Instant::now()).cars.is_empty() && told.due.is_empty());
        over();
    }

    /// The word that one was sprayed is said once: lost with the line, it is said again when they are back.
    #[test]
    fn a_vehicle_that_was_sprayed_while_the_line_was_cut_is_told_again() {
        const GUEST: u32 = 0x51A1_C010;
        let t = street();
        t.player(HERE);
        let cars = the_hosts(&t, 2);
        cars.iter().for_each(|car| _ = give_part(*car, &[0x100], 1, 1));
        let numbers: Vec<u32> = cars.iter().map(|car| fake_title::number(*car)).collect();
        let mut told = LooksTold::default();
        let mut step = |asked: &[u32], ms: u64| {
            told.asked(GUEST, &asked.iter().map(|id| LookOf::itself(*id)).collect::<Vec<_>>());
            told.who_is_back(GUEST, ms);
            let mut all = Vec::new();
            for _ in 0..5 {
                let looks = told.answers(BASE, &t.table, GUEST, ms, Instant::now()).cars;
                told.went_out(GUEST, &looks, true, ms);
                all.extend(looks);
            }
            all.iter().map(|look| (look.net_id, look.items.clone())).collect::<std::collections::BTreeMap<_, _>>()
        };
        assert_eq!(step(&numbers, 1_000).len(), 2);
        set_items(part_of(numbers[0]), &[0x155]);
        assert_eq!(step(&[], 1_000 + LOOK_AGAIN_MS).get(&numbers[0]), Some(&vec![0x155]), "said, and lost");
        assert!([11_250, 12_000].iter().all(|ms| step(&[], *ms).len() == 1), "and twice more, lost as well");
        assert!(step(&[], 13_000).is_empty());
        crate::coop::leonida_back_for_tests(GUEST);
        let again = step(&[], 14_000);
        assert_eq!((again.len(), again.get(&numbers[0])), (2, Some(&vec![0x155])));
        assert!(step(&[], 14_100).is_empty(), "once");
        over();
    }

    /// So many vehicles of the host's own world, ten metres apart, which the host knows by their numbers.
    fn the_hosts(t: &Title, many: usize) -> Vec<u64> {
        let cars: Vec<u64> = (1..=many).map(|i| t.make(Kind::Vehicle, [HERE[0] + 10.0 * i as f32, HERE[1], HERE[2]])).collect();
        let mut map = std::collections::HashMap::new();
        for car in &cars {
            fake_title::set_model(*car, MODEL);
            map.insert(fake_title::number(*car), (true, *car, fake_title::number(*car)));
        }
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = Some(map);
        cars
    }

    /// Not a test: how long a street of three hundred vehicles with sixty items each takes, there and here, in the tests' build.
    #[test]
    #[ignore = "a measure"]
    fn how_long_a_street_takes() {
        let t = street();
        t.player(HERE);
        let keys: Vec<u32> = (1..=60).map(|sort| sort << 8 | 1).collect();
        let cars = the_hosts(&t, 300);
        cars.iter().for_each(|car| _ = give_part(*car, &keys, 1, 1));
        let mut told = LooksTold::default();
        told.asked(9, &cars.iter().map(|car| LookOf::itself(fake_title::number(*car))).collect::<Vec<_>>());
        let (mut steps, mut most, mut said) = (0, 0, 0);
        while said < 300 && steps < 400 {
            let began = Instant::now();
            let looks = told.answers(BASE, &t.table, 9, 3_000, began).cars;
            told.went_out(9, &looks, true, 3_000);
            (steps, most, said) = (steps + 1, most.max(began.elapsed().as_micros()), said + looks.len());
        }
        let began = Instant::now();
        told.answers(BASE, &t.table, 9, 3_100, began);
        println!("host: {said} looks in {steps} steps, {most} us at most; {} us once all are said", began.elapsed().as_micros());
        let slots: Vec<_> = (1..=300u32)
            .map(|id| {
                crate::coop::leonida_look_for_tests(look(id, &keys));
                let one = car(&t, id, id as f32);
                give_part(one.ent_ptr, &[0x102, 0x201], 1, 1);
                one
            })
            .collect();
        let mut took = Vec::new();
        for _ in 0..200 {
            the_title_sees_to_it();
            let began = Instant::now();
            dress_the_hosts_cars(BASE, &t.table, &slots, HERE, [0; 2]);
            took.push(began.elapsed().as_micros());
            step_fresh(BASE, &t.table);
        }
        let last = took[150..].iter().sum::<u128>() / 50;
        // (The most of all is when another program had the core.)
        let mut work: Vec<u128> = took[..150].to_vec();
        work.sort_unstable();
        println!("guest: {} us in the middle, {} in 95 of 100, {} at most while they are dressed, {last} us once all are", work[75], work[142], work[149]);
        over();
    }

    /// A friend's own vehicle gets all that they say is on it, and not the first two dozen items; with a friend whose game
    /// does not say it, or for a car of this world that they borrowed, the engine's own way is left to it.
    #[test]
    fn a_friends_vehicle_is_dressed_as_theirs() {
        let t = street();
        let veh = car(&t, 1, 5.0).ent_ptr;
        let dress = |veh| dress_a_friends(BASE, &t.table, 77, veh, MODEL);
        assert_eq!(dress(veh), None, "nothing was said");
        let items: Vec<u32> = (1..=60).map(|sort| sort << 8 | 1).collect();
        crate::coop::leonida_their_look_for_tests(77, look(u32::MAX, &items));
        made_unpainted(BASE, &t.table, veh);
        assert_eq!(dress(veh), Some(false), "its part is not there yet");
        give_part(veh, &[0x105, 0x210], 1, 1);
        let done = (0..6).map(|_| (the_title_sees_to_it(), dress(veh)).1).position(|done| done == Some(true));
        step_fresh(BASE, &t.table);
        assert!(done.is_some() && worn(veh) == items && !is_unpainted(veh), "{done:?}");
        let borrowed = t.make(Kind::Vehicle, HERE);
        fake_title::set_model(borrowed, MODEL);
        assert_eq!(dress(borrowed), None);
        let kept = [4, VEH_POP_TYPE_PERMANENT, 7].map(|kind| (fake_title::set_kind(borrowed, kind), keeps_its_look(&t.table, borrowed)).1);
        assert_eq!(kept, [true; 3], "one of the traffic too: this player may take it back and keep it");
        fake_title::set_kind(veh, VEH_POP_TYPE_PERMANENT);
        assert!(!keeps_its_look(&t.table, veh), "what was made for the session");
        assert_eq!(dress_a_friends(BASE, &t.table, 77, veh, MODEL + 1), None, "they are in another one by now");
        // What is left to the engine: the light under it alone.
        let bag = crate::coop::BagKind::VehicleAppearance {
            veh_model_hash: MODEL,
            primary_rgb: [1; 3],
            secondary_rgb: [2; 3],
            pearl_rgb: [3; 3],
            wheel_rgb: [4; 3],
            neon_rgb: [5; 3],
            neon_flags: 0xF,
            plate: *b"FRIEND\0\0",
            mod_kit: 6,
            mods: vec![crate::coop::VehModItem { slot_hash: 0, mod_hash: 7 }],
            custom_paint_flags: 0xFF,
        };
        let crate::coop::BagKind::VehicleAppearance { primary_rgb, wheel_rgb, neon_rgb, neon_flags, mods, mod_kit, custom_paint_flags, .. } = light_under_it(&bag) else {
            panic!("another bag");
        };
        assert_eq!((primary_rgb, wheel_rgb, neon_rgb, neon_flags), ([0; 3], [0; 3], [5; 3], 0xF));
        assert!(mods.is_empty() && mod_kit == 0 && custom_paint_flags == crate::coop::VEH_CUSTOM_PAINT_NEON);
        over();
    }

    /// One of the host's cars here, dressed as there with three parts of theirs, their kit and their colours.
    fn dressed_car(t: &Title, own: &[u32]) -> CoopWorldSyncSlot {
        let slot = car(t, 9, 5.0);
        give_part(slot.ent_ptr, own, 1, 1);
        leonida_forget_looks();
        WARDROBE.lock().unwrap().get_or_insert_default().kits = Some([(MODEL, 7), (MODEL, 8)].into());
        crate::coop::leonida_look_for_tests(CarLook { kit: 8, ..look(9, &[0x1EE, 0x202, 0x4EE]) });
        (0..6).for_each(|_| update(t, std::slice::from_ref(&slot)));
        assert_eq!((worn(slot.ent_ptr), kit_worn(slot.ent_ptr)), (vec![0x1EE, 0x202, 0x4EE], 8));
        slot
    }

    fn kit_worn(veh: u64) -> u32 {
        kit_of(&RvaTable::default(), part_of(fake_title::number(veh)))
    }

    /// Who takes the wheel of a copy has it as this game made it, and nothing of a friend's comes on it any more: none of
    /// their parts gets into a garage with it.
    #[test]
    fn what_this_player_takes_has_nothing_of_a_friends() {
        let t = street();
        let me = t.player(HERE);
        let own = [0x101, 0x202, 0x303];
        let slot = dressed_car(&t, &own);
        let veh = slot.ent_ptr;
        let drives = |veh: Option<u64>| {
            step_taken(BASE, &t.table, veh, me);
            the_title_sees_to_it();
        };
        (0..4).for_each(|_| drives(None));
        assert_eq!(worn(veh), [0x1EE, 0x202, 0x4EE], "beside it, or in it with a friend at the wheel");
        (0..2).for_each(|_| drives(Some(veh)));
        assert_eq!((worn(veh), kit_worn(veh)), (own.to_vec(), 7));
        assert_eq!(get::<u8>(part_of(fake_title::number(veh)), COMBO), 5, "one of the colours its model is made in");
        drives(Some(veh));
        assert!(!GIVES_PARTS_BACK.load(Ordering::SeqCst), "and that is all");
        // The host has it changed meanwhile; a friend whose vehicle it is says what theirs looks like: not here any more.
        crate::coop::leonida_look_for_tests(look(9, &[0x1EE, 0x5EE]));
        (0..200).for_each(|_| update(&t, std::slice::from_ref(&slot)));
        crate::coop::leonida_their_look_for_tests(77, look(u32::MAX, &[0x1EE, 0x5EE]));
        (0..6).for_each(|_| (assert_eq!(dress_a_friends(BASE, &t.table, 77, veh, MODEL), Some(false)), the_title_sees_to_it()).1);
        assert!(keeps_its_look(&t.table, veh) && friends_parts(BASE, &t.table, veh) == FriendsParts::Never);
        assert_eq!(worn(veh), own);
        // What the player has put on it themselves is theirs.
        on(part_of(fake_title::number(veh)), 0x777);
        (0..4).for_each(|_| drives(Some(veh)));
        assert_eq!(worn(veh), [0x101, 0x202, 0x303, 0x777]);
        over();
    }

    /// Its plate and the light under it too, and the part of its own that says what is on the plate.
    #[test]
    fn what_this_player_takes_has_its_own_plate_and_light() {
        /// In the tests' part of a vehicle: where the text of the plate is. And the item that writes it.
        const PLATE: u64 = 0x4F0;
        const PLATE_PART: u32 = 0x901;
        /// The part with a vehicle's lamps, and what its light is drawn with.
        static LAMPS: [AtomicU64; 128] = [const { AtomicU64::new(0) }; 128];
        static DRAWN: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
        /// The title does not have them at the moment.
        static NO_LAMPS: AtomicBool = AtomicBool::new(false);
        extern "system" fn lamps_of(_: u32) -> u64 {
            if NO_LAMPS.load(Ordering::SeqCst) { 0 } else { LAMPS.as_ptr() as u64 }
        }
        extern "system" fn drawn_with(_: u64) -> u64 {
            DRAWN.as_ptr() as u64
        }
        extern "system" fn channels(lamps: u64, all: *const u8) {
            // SAFETY: what the engine gives the title.
            put(lamps, 0x280, unsafe { all.add(8).cast::<[u8; 4]>().read_unaligned() });
        }
        extern "system" fn colour(_: *const trainer::ScriptHandle, r: u32, g: u32, b: u32) {
            put(DRAWN.as_ptr() as u64, 0x10, [r, g, b].map(|c| c as f32 / 255.0));
        }
        extern "system" fn asks(query: *mut [u8; 0x38]) -> *mut [u8; 0x38] {
            query
        }
        extern "system" fn finds(part: u64, query: *mut [u8; 0x38]) -> u8 {
            let has = items_on(&RvaTable::default(), part).unwrap().contains(&PLATE_PART);
            // SAFETY: as above.
            unsafe { query.cast::<u8>().add(0x18).cast::<u64>().write_unaligned(if has { item(PLATE_PART) } else { 0 }) };
            u8::from(has)
        }
        let mut t = street();
        let me = t.player(HERE);
        let of = |f: *const ()| f as u64 - BASE;
        t.table.fn_get_veh_mod_comp = of(part_of as *const ());
        t.table.veh_mod_comp_plate_text_off = PLATE;
        t.table.fn_veh_plate_attr_query_init = of(asks as *const ());
        t.table.fn_veh_mod_comp_find_attr = of(finds as *const ());
        t.table.fn_veh_mod_comp_remove_item = of(off as *const ());
        t.table.fn_get_veh_engine_comp = of(lamps_of as *const ());
        t.table.fn_get_veh_shader_effect = of(drawn_with as *const ());
        t.table.fn_veh_set_neon_flags = of(channels as *const ());
        t.table.fn_veh_set_primary_rgb_native = of(colour as *const ());
        (t.table.veh_shader_rgb, t.table.model_info_veh_type, t.table.entity_draw_handler) = (0x10, 0x10, 0x28);
        let slot = car(&t, 9, 5.0);
        let veh = slot.ent_ptr;
        // (Something it is drawn by.)
        put(veh, 0x28, LAMPS.as_ptr() as u64);
        let own = [0x101, PLATE_PART];
        let part = give_part(veh, &own, 1, 1);
        put(part, PLATE, *b"OWN 1234");
        assert!(apply_vehicle_neon_on(BASE, &t.table, veh, [255, 0, 0], 0b0011));
        let its_own = (*b"OWN 1234", (Some([255, 0, 0]), 0b0011));
        let is = || (read_veh_plate_8(BASE, &t.table, veh), read_vehicle_neon_state(BASE, &t.table, veh));
        assert_eq!(is(), its_own);
        crate::coop::leonida_look_for_tests(CarLook { plate: *b"FRIEND 7", ..look(9, &[0x1EE, 0x902]) });
        (0..140).for_each(|_| update(&t, std::slice::from_ref(&slot)));
        assert!(apply_vehicle_neon_on(BASE, &t.table, veh, [0, 255, 0], 0b1111));
        assert_eq!((worn(veh), is()), (vec![0x1EE, 0x902], (*b"FRIEND 7", (Some([0, 255, 0]), 0b1111))));
        // (At the first look its light cannot be put on: that is not the last word of it.)
        NO_LAMPS.store(true, Ordering::SeqCst);
        step_taken(BASE, &t.table, Some(veh), me);
        NO_LAMPS.store(false, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(PLATE_AGAIN_MS + 20));
        for _ in 0..5 {
            step_taken(BASE, &t.table, Some(veh), me);
            the_title_sees_to_it();
        }
        assert_eq!((worn(veh), is()), (own.to_vec(), its_own));
        assert!(!GIVES_PARTS_BACK.load(Ordering::SeqCst));
        over();
    }

    /// Taken while the title is still at the friend's parts: they come off all the same.
    #[test]
    fn parts_that_wait_when_it_is_taken_come_off_too() {
        let t = street();
        let me = t.player(HERE);
        let own = [0x101, 0x202, 0x303];
        let slot = dressed_car(&t, &own);
        let (veh, part) = (slot.ent_ptr, part_of(fake_title::number(slot.ent_ptr)));
        on(part, 0x5EE);
        step_taken(BASE, &t.table, Some(veh), me);
        assert!(was_taken(&t.table, veh));
        for _ in 0..4 {
            the_title_sees_to_it();
            step_taken(BASE, &t.table, Some(veh), me);
        }
        assert_eq!((worn(veh), GIVES_PARTS_BACK.load(Ordering::SeqCst)), (own.to_vec(), false));
        // Also when all that is on it is its own, and a friend's waits.
        let other = car(&t, 10, 9.0).ent_ptr;
        give_part(other, &own, 1, 1);
        assert_eq!(friends_parts(BASE, &t.table, other), FriendsParts::GoOn);
        on(part_of(fake_title::number(other)), 0x5EE);
        for _ in 0..4 {
            step_taken(BASE, &t.table, Some(other), me);
            the_title_sees_to_it();
        }
        assert_eq!(worn(other), own);
        // One of this game's own world that the player drives is theirs, with all it has.
        let mine = t.make(Kind::Vehicle, HERE);
        give_part(mine, &[0x909], 1, 1);
        (0..3).for_each(|_| (step_taken(BASE, &t.table, Some(mine), me), the_title_sees_to_it()).1);
        assert!(worn(mine) == [0x909] && !was_taken(&t.table, mine));
        over();
    }

    /// `LEONIDA_TITLE_EXE`: the title's own program, whose code is compared and not kept.
    #[test]
    fn the_title_has_the_calls_for_a_look_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let table = RvaTable::leonida_embedded();
        for key in [&PART_OF, &PUT_ON, &TAKE_OFF, &SET_KIT, &SET_COMBO, &PAINT_ANEW] {
            let code = place_hook_tests::bytes_in_file::<34>(&file, table.leonida_rva(key.name));
            assert!(code.is_some_and(|code| key.matches(&code)), "{}", key.name);
        }
    }
}
