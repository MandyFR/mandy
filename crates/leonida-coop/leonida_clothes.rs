// The host's people wear at a guest's what they wear at the host's: included into `hook.rs`. Written for Leonida.
//
// Most of the title's people wear an outfit it has a key for. Some wear one that was put together of single pieces, and has
// none: a guest was told nothing of it, and they stood there with another face, another skin and other clothes.
//
// The title keeps each such outfit as a recipe, in one pool of 192: the pieces, each with its variation, and two sorts of
// lists that go over all of them, of keys and of numbers, as the colour of skin and hair ([`recipe_of`]). A guest asks the
// host for it, the nearest first ([`Clothing::ask`]); the host reads it ([`clothes_of`]); and the guest has its own title put
// the same together ([`put_together`]) by the calls that dress the other players (`leonida_outfit.rs`), and puts it on once
// the title has loaded what it takes ([`Clothing::puts_on`]). Whoever is made for it is not seen before, for a moment
// ([`waits_for_their_clothes`]).
//
// Nobody is touched who is not all there (`leonida_all_there.rs`). A piece this game does not have is left out, and with too few
// left they stay as the title made them. Nothing is given or unlocked: the outfit goes with who wears it.

use crate::coop::{LookOf, Clothes, ClothesList};

/// The title's pool of recipes comes right after the number of them. In each: its key and a second word, which whoever
/// wears it is marked with; the outfit it was put together over; where its lists and its pieces are, and how many; and that
/// it is done.
const RECIPES_AFTER: usize = 4;
const RECIPE_LONG: usize = 0x80;
const RECIPE_OVER: usize = 0x14;
const RECIPE_KEYS: (usize, usize) = (0x20, 0x28);
const RECIPE_NUMBERS: (usize, usize) = (0x38, 0x40);
const RECIPE_PIECES: (usize, usize) = (0x50, 0x4C);
const RECIPE_DONE: usize = 0x7C;
/// That this engine holds it: the title lets go of one more when it is given back.
const RECIPE_HELD: usize = 0x7D;
/// That it is taken, and that it was given back and is still wanted: the title begins one that is neither (`0x1ad8dae`).
const RECIPE_TAKEN: usize = 0x7A;
const RECIPE_GOES: usize = 0x7E;
/// In a list: how long it is, and where it is. Its key comes first.
const LIST_LONG: usize = 0x18;
const LIST_HOW_LONG: usize = 0xC;
const LIST_AT: usize = 0x10;
/// More than the title has.
const RECIPES_MOST: u32 = 1_024;
/// The title's look-up of a recipe, by whose code the pool is where the table says, and as it is read here.
const RECIPE_LOOK_UP: PrologueKey<34> = PrologueKey::new("metaped_composer_lookup", 0x93a6_f11d_6e87_97c2);

/// Of the 192 so many are for the host's people at the most: the title and the players need some.
const CLOTHED_MOST: usize = 120;
/// Nor is anything begun with more than so much of them taken, in quarters, by whomever; that is looked at again after so
/// many updates.
const TAKEN_QUARTERS: usize = 3;
const ROOM_LOOKED_FOR_AFTER: u32 = 60;
/// So many are waited for at a time.
const LOADING_AT_ONCE: usize = 25;
/// An outfit is waited for so many updates.
const LOADED_WITHIN: u8 = 96;
/// What of an update it may take, in microseconds: whether there is time is asked before each. One is seen to in any case.
const CLOTHED_US: f32 = 500.0;
/// Whom there is anything to do with is looked up at one update of so many.
const LOOKED_FOR_AT: u32 = 4;
/// Of a recipe so much must be known to this game, in quarters.
const KNOWN_QUARTERS: usize = 3;
/// Somebody just made is out of sight for so long at the most, and not this near to the player.
const UNCLOTHED_MOST_MS: u64 = 900;
const UNCLOTHED_FROM_M: f32 = 12.0;

// ---- The host's side ----

fn word_in(of: &[u8], at: usize) -> u32 {
    of.get(at..at + 4).and_then(|four| four.try_into().ok()).map_or(0, u32::from_le_bytes)
}

fn place_in(of: &[u8], at: usize) -> usize {
    of.get(at..at + 8).and_then(|eight| eight.try_into().ok()).map_or(0, u64::from_le_bytes) as usize
}

/// So many of the title's things of `long` bytes from `at` on.
fn all_at(at: usize, many: usize, long: usize) -> Option<Vec<u8>> {
    let mut all = vec![0u8; many * long];
    (many == 0 || at > 0x10000 && trainer::safe_read_bytes(at, &mut all)).then_some(all)
}

/// A recipe's lists of one sort. One that is empty, or longer than any that is told, is left out.
fn lists_in(recipe: &[u8], (at, many): (usize, usize)) -> Vec<ClothesList> {
    use menyoo_mp_proto::clothes::{LISTS_MOST, VALUES_MOST};
    let many = (word_in(recipe, many) & 0xFFFF) as usize;
    let all = all_at(place_in(recipe, at), many.min(LISTS_MOST), LIST_LONG).unwrap_or_default();
    let list = |one: &[u8]| {
        let long = Some(word_in(one, LIST_HOW_LONG) as usize).filter(|long| (1..=VALUES_MOST).contains(long))?;
        let values = all_at(place_in(one, LIST_AT), long, 4)?;
        Some((word_in(one, 0), values.chunks_exact(4).map(|value| word_in(value, 0)).collect())).filter(|list| list.0 != 0)
    };
    all.chunks_exact(LIST_LONG).filter_map(list).collect()
}

fn recipes_are_known(base: u64, rvas: &RvaTable) -> bool {
    let look = || {
        let at = rvas.leonida_rva(RECIPE_LOOK_UP.name);
        let known = at != 0 && trainer::safe_read::<[u8; 34]>((base + at) as usize).is_some_and(|code| RECIPE_LOOK_UP.matches(&code));
        if !known {
            tracing::warn!("online: {}: other code there; an outfit that was put together is not told", RECIPE_LOOK_UP.name);
        }
        known
    };
    static KNOWN: OnceLock<bool> = OnceLock::new();
    rvas.g_metaped_composer_pool_cap != 0 && (cfg!(test) || *KNOWN.get_or_init(look))
}

/// How many recipes may still be begun: the title's own, the players' and the ones it waits to be rid of count too.
fn recipes_left(base: u64, rvas: &RvaTable) -> usize {
    let count = (base + rvas.g_metaped_composer_pool_cap) as usize;
    let pool = || {
        let many = trainer::safe_read::<u32>(count).filter(|many| (1..=RECIPES_MOST).contains(many))? as usize;
        Some((many, all_at(count + RECIPES_AFTER, many, RECIPE_LONG)?))
    };
    // (In a build whose pool is not where it is looked for the title says itself when there is none left.)
    let Some((many, pool)) = Some(()).filter(|()| recipes_are_known(base, rvas)).and_then(|()| pool()) else { return CLOTHED_MOST };
    let taken = pool.chunks_exact(RECIPE_LONG).filter(|one| one[RECIPE_TAKEN] != 0 || one[RECIPE_GOES] != 0).count();
    (many * TAKEN_QUARTERS / 4).saturating_sub(taken)
}

/// The recipe of the outfit that goes by this key and second word: the outfit it is over, its pieces and its lists.
fn recipe_of(base: u64, rvas: &RvaTable, goes_by: [u32; 2]) -> Option<Clothes> {
    let count = (base + rvas.g_metaped_composer_pool_cap) as usize;
    if goes_by[0] == 0 || !recipes_are_known(base, rvas) {
        return None;
    }
    let many = trainer::safe_read::<u32>(count).filter(|many| (1..=RECIPES_MOST).contains(many))?;
    let pool = all_at(count + RECIPES_AFTER, many as usize, RECIPE_LONG)?;
    let is_it = |one: &&[u8]| [word_in(one, 0), word_in(one, 4)] == goes_by && one[RECIPE_DONE] == 1;
    let recipe = pool.chunks_exact(RECIPE_LONG).find(is_it)?;
    let pieces = word_in(recipe, RECIPE_PIECES.1) as usize;
    let pieces = Some(pieces).filter(|many| (1..=menyoo_mp_proto::clothes::PIECES_MOST).contains(many))?;
    let pieces = all_at(place_in(recipe, RECIPE_PIECES.0), pieces, 8)?;
    Some(Clothes {
        outfit: word_in(recipe, RECIPE_OVER),
        pieces: pieces.chunks_exact(8).map(|one| [word_in(one, 0), word_in(one, 4)]).filter(|one| one[0] != 0).collect(),
        keys: lists_in(recipe, RECIPE_KEYS),
        numbers: lists_in(recipe, RECIPE_NUMBERS),
        ..Clothes::default()
    })
}

/// Whoever was asked for, on foot or in a seat of a vehicle, with their number. `None`: nobody of the host's own is there.
fn who_was_asked_for(base: u64, rvas: &RvaTable, asked: LookOf) -> Option<(u64, u32)> {
    let (is_veh, entity) = the_hosts_own(asked.net_id)?;
    let ped = match asked.seat {
        None if !is_veh => entity,
        Some(seat) if is_veh && vehicle_is_all_there(base, rvas, entity, asked.net_id) => {
            let seat = if seat == 0 { resolve_driver_seat_idx(base, rvas, entity) } else { i32::from(seat) };
            read_veh_seat_ped_safe(base, rvas, entity, seat)?
        }
        _ => return None,
    };
    let number = if asked.seat.is_none() { asked.net_id } else { entity_number(rvas, ped) };
    still_stands(base, rvas, ped, number).then_some((ped, number))
}

/// What somebody wears, and whether that is all of it. `None`: they are not there any more; `Some(None)`: not all there yet,
/// or going.
fn clothes_of(base: u64, rvas: &RvaTable, asked: LookOf) -> Option<Option<(Clothes, bool)>> {
    let (ped, number) = who_was_asked_for(base, rvas, asked)?;
    if !person_is_all_there(base, rvas, ped, number) {
        return Some(None);
    }
    let recipe = match outfit_worn(base, rvas, number) {
        WearsOutfit::Known(outfit) => Some(Clothes { outfit, ..Clothes::default() }),
        WearsOutfit::PutTogether(goes_by) => recipe_of(base, rvas, goes_by),
        WearsOutfit::None => None,
    };
    let told = recipe.and_then(|mut is| is.fits().map(|whole| (is, whole)));
    // (Nothing on it: this host cannot say.)
    let (is, whole) = told.unwrap_or((Clothes::default(), true));
    Some(Some((Clothes { net_id: asked.net_id, seat: asked.seat, model: read_entity_model_hash64(ped), ..is }, whole)))
}

// ---- A guest's side ----

/// The title's own calls to put an outfit together and to have somebody wear it, as `leonida_outfit.rs` makes them.
#[derive(Clone, Copy)]
struct ClothesCalls {
    lock: *mut u8,
    take_lock: extern "system" fn(*mut u8),
    give_lock: extern "system" fn(*mut u8),
    /// `(the recipe's number, whether it was used again, 0)`.
    begin: extern "system" fn(*mut u32, *mut u8, u8),
    give_back: extern "system" fn(u32),
    empty: extern "system" fn(u32),
    recipe: extern "system" fn(u32) -> u64,
    /// `(a piece and its variation, the recipe, 0, 0)`.
    piece: extern "system" fn(*const [u32; 2], u32, u8, u8) -> u8,
    finish: extern "system" fn(u64) -> u8,
    is_loaded: extern "system" fn(*const [u8; 12]) -> u8,
    /// `(who, the outfit, 2 for in place of all they wear, 0, 0, 0)`.
    wear: extern "system" fn(u64, *const [u8; 12], u8, *const u8, *const AlignedZero32, *const AlignedZero32) -> u8,
}

impl ClothesCalls {
    fn of(base: u64, rvas: &RvaTable) -> Option<Self> {
        if !has_metaped_composer_rvas(rvas) {
            return None;
        }
        let wear = if rvas.fn_apply_metaped_item_direct != 0 { rvas.fn_apply_metaped_item_direct } else { rvas.fn_apply_metaped_outfit_direct };
        let at = |rva: u64| (base + rva) as usize;
        // SAFETY: the title's own functions by the table of its build, as the engine calls them for the other players.
        Some(unsafe {
            Self {
                lock: at(rvas.g_metaped_composer_lock) as *mut u8,
                take_lock: std::mem::transmute::<usize, extern "system" fn(*mut u8)>(at(rvas.fn_metaped_lock_acquire)),
                give_lock: std::mem::transmute::<usize, extern "system" fn(*mut u8)>(at(rvas.fn_metaped_lock_release)),
                begin: std::mem::transmute::<usize, extern "system" fn(*mut u32, *mut u8, u8)>(at(rvas.fn_metaped_composer_alloc)),
                give_back: std::mem::transmute::<usize, extern "system" fn(u32)>(at(rvas.fn_metaped_composer_release)),
                empty: std::mem::transmute::<usize, extern "system" fn(u32)>(at(rvas.fn_metaped_composer_clear)),
                recipe: std::mem::transmute::<usize, extern "system" fn(u32) -> u64>(at(rvas.fn_metaped_composer_lookup)),
                piece: std::mem::transmute::<usize, extern "system" fn(*const [u32; 2], u32, u8, u8) -> u8>(at(rvas.fn_metaped_composer_add_item)),
                finish: std::mem::transmute::<usize, extern "system" fn(u64) -> u8>(at(rvas.fn_metaped_composer_finalize)),
                is_loaded: std::mem::transmute::<usize, extern "system" fn(*const [u8; 12]) -> u8>(at(rvas.fn_is_metaped_handle_loaded)),
                wear: std::mem::transmute::<
                    usize,
                    extern "system" fn(u64, *const [u8; 12], u8, *const u8, *const AlignedZero32, *const AlignedZero32) -> u8,
                >(at(wear)),
            }
        })
    }
}

/// Of `pieces` those this game has, for somebody of `ped`'s sort.
fn pieces_known(base: u64, rvas: &RvaTable, ped: u64, pieces: &[[u32; 2]]) -> Vec<[u32; 2]> {
    let sort = read_ped_metaped_type(base, rvas, ped);
    let known = |piece: &&[u32; 2]| {
        if rvas.fn_metaped_validate_item_var == 0 {
            return true;
        }
        // SAFETY: the title's own question whether it has a piece in a variation, in a catalogue: 0 for all, or their sort's.
        let has: extern "system" fn(u8, u32, u32) -> u8 =
            unsafe { std::mem::transmute((base + rvas.fn_metaped_validate_item_var) as usize) };
        has(0, piece[0], piece[1]) != 0 || sort != 0 && has(sort, piece[0], piece[1]) != 0
    };
    pieces.iter().filter(|piece| is_composer_item_pair_safe(piece[0], piece[1])).filter(known).copied().collect()
}

/// Has the title take what goes with some pieces only for the time one is put together, as the engine does for a player.
fn also_allowed(base: u64, rvas: &RvaTable, pieces: &[[u32; 2]]) -> Vec<u64> {
    if rvas.fn_metaped_lookup_item_tag_92f4 == 0 || rvas.fn_metaped_whitelist_add == 0 || rvas.fn_metaped_whitelist_remove == 0 {
        return Vec::new();
    }
    // SAFETY: the title's own functions, as `compose_and_queue_bare_outfit_for_ped_ex` calls them.
    let (goes_with, allow): (extern "system" fn(u32, u32, u8) -> u64, extern "system" fn(u64)) = unsafe {
        (
            std::mem::transmute((base + rvas.fn_metaped_lookup_item_tag_92f4) as usize),
            std::mem::transmute((base + rvas.fn_metaped_whitelist_add) as usize),
        )
    };
    let mut all: Vec<u64> = Vec::new();
    for piece in pieces {
        let at = Some(goes_with(piece[0], piece[1], 0)).filter(|at| *at > 0x10000);
        let what = at.and_then(|at| trainer::safe_read::<u64>((at + 8) as usize)).unwrap_or(0);
        if what != 0 && !all.contains(&what) {
            allow(what);
            all.push(what);
        }
    }
    all
}

fn no_longer_allowed(base: u64, rvas: &RvaTable, all: &[u64]) {
    if all.is_empty() {
        return;
    }
    // SAFETY: as above.
    let forbid: extern "system" fn(u64) = unsafe { std::mem::transmute((base + rvas.fn_metaped_whitelist_remove) as usize) };
    all.iter().for_each(|what| forbid(*what));
}

/// An outfit of this game's own pool, by the title's number for its recipe, and how the title names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MadeOutfit {
    recipe: u32,
    outfit: [u8; 12],
}

/// Why the title did not put an outfit together: it has no room for another, which passes, or it would not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NotMade {
    NoRoom,
    WouldNot,
}

/// Has the title put `pieces` together, with the lists of `like` over them, and load what it takes.
fn put_together(base: u64, rvas: &RvaTable, like: &Clothes, pieces: &[[u32; 2]]) -> Result<MadeOutfit, NotMade> {
    let calls = ClothesCalls::of(base, rvas).ok_or(NotMade::WouldNot)?;
    (calls.take_lock)(calls.lock);
    let (mut recipe, mut again) = (0xFFFFu32, 0u8);
    (calls.begin)(&mut recipe, &mut again, 0);
    if recipe & 0xFFFF == 0xFFFF {
        (calls.give_lock)(calls.lock);
        return Err(NotMade::NoRoom);
    }
    (calls.empty)(recipe);
    let at = (calls.recipe)(recipe) as usize;
    // (The title puts one on it by itself, and adds to a list that is there: what it has is not given again, and no list gets
    // longer than the title has room for.)
    let begun = all_at(at, 1, RECIPE_LONG).unwrap_or_default();
    let lists = [
        (rvas.fn_metaped_composer_add_hash_tag, &like.keys, lists_in(&begun, RECIPE_KEYS)),
        (rvas.fn_metaped_composer_add_int_tag, &like.numbers, lists_in(&begun, RECIPE_NUMBERS)),
    ];
    for (add, lists, there) in lists.into_iter().filter(|(add, ..)| *add != 0) {
        // SAFETY: the title's own call: `(the key, a list as the title has them, the recipe)`; it takes a copy of the list.
        let add: extern "system" fn(u32, *const AtArray16Mut, u32) = unsafe { std::mem::transmute((base + add) as usize) };
        for (key, values) in lists {
            let has = there.iter().find(|list| list.0 == *key).map_or(&[][..], |list| &list.1);
            let mut values: Vec<u32> = values.iter().filter(|value| !has.contains(value)).copied().collect();
            values.truncate(menyoo_mp_proto::clothes::VALUES_MOST.saturating_sub(has.len()));
            if values.is_empty() {
                continue;
            }
            let list = AtArray16Mut { cap: values.len() as u32, len: values.len() as u32, ptr: values.as_mut_ptr() };
            add(*key, &raw const list, recipe);
        }
    }
    let allowed = also_allowed(base, rvas, pieces);
    let taken = pieces.iter().filter(|piece| (calls.piece)(*piece, recipe, 0, 0) != 0).count();
    let mut outfit = [0u8; 12];
    // (The outfit it is over, by the host's word, is not written down: the title goes from each to the one below for as long as
    // there is one, `0x1808c0`, and one that is below itself is without an end. Nor is that place ever emptied. A host whose
    // game put it together has none there.)
    let done = at > 0x10000
        && taken != 0
        && taken * 4 >= like.pieces.len() * KNOWN_QUARTERS
        && (calls.finish)(at as u64) != 0
        && trainer::safe_read_bytes(at, &mut outfit)
        && word_in(&outfit, 0) != 0;
    if done {
        // (With all its details, for near and for far.)
        outfit[0x0a] = 0x0f;
        load_outfit(base, rvas, &outfit);
        let _ = trainer::safe_write::<u8>(at + RECIPE_HELD, 1);
    }
    no_longer_allowed(base, rvas, &allowed);
    if !done {
        (calls.give_back)(recipe);
    }
    (calls.give_lock)(calls.lock);
    done.then_some(MadeOutfit { recipe, outfit }).ok_or(NotMade::WouldNot)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PutsOn {
    /// Nothing was asked of the title yet.
    Nothing,
    /// Put together, and waited for so many updates more.
    Loads(MadeOutfit, u8),
    On(MadeOutfit),
    /// They stay as the title made them.
    Stays,
}

/// One of the host's people here.
#[derive(Clone, Copy, Debug)]
struct Clothed {
    number: u32,
    who: LookOf,
    /// They were all there at an update before.
    whole: bool,
    puts: PutsOn,
}

/// One of the host's people whose clothes are to be put together: how far off they are, whose, of which model, and who
/// stands for them here (0: nobody yet).
#[derive(Clone, Copy, Debug)]
struct ToClothe {
    away: f32,
    who: LookOf,
    model: u64,
    ped: u64,
}

#[derive(Debug, Default)]
struct Clothing {
    all: std::collections::BTreeMap<u64, Clothed>,
    wanted: Vec<ToClothe>,
    asked: std::collections::BTreeMap<LookOf, u64>,
    turn: u32,
    /// The title had no room: nothing is begun for so many updates more. And how often that was so.
    full_for: u32,
    no_room: usize,
    takes: LookTakes,
    said_ms: u64,
    put_on: usize,
    left_out: usize,
    took_us: u128,
    one_us: f32,
}

static CLOTHING: Mutex<Option<Clothing>> = Mutex::new(None);
/// Who is out of sight until they are dressed: their character, its number, and since when.
static UNCLOTHED: Mutex<Vec<(u64, u32, u64)>> = Mutex::new(Vec::new());

impl Clothing {
    /// Asks for what was not heard, the nearest first, whether they are made here yet or not.
    fn ask(&mut self, now_ms: u64) {
        self.asked.retain(|_, ms| now_ms.saturating_sub(*ms) < LOOK_ASKED_AGAIN_MS);
        let unsaid = |who: &LookOf| !self.asked.contains_key(who) && crate::coop::leonida_clothes_of(*who).is_none();
        let unsaid: Vec<LookOf> = self.wanted.iter().map(|one| one.who).filter(unsaid).collect();
        self.asked.extend(unsaid.iter().map(|who| (*who, now_ms)));
        crate::coop::leonida_ask_looks(unsaid.into_iter());
    }

    /// Of the recipes of those who went nothing is held any more.
    fn lets_go(&mut self, base: u64, rvas: &RvaTable, goes: impl Fn(u64, &Clothed) -> bool) {
        let held = |one: Clothed| match one.puts {
            PutsOn::Loads(what, _) | PutsOn::On(what) => Some(what),
            PutsOn::Nothing | PutsOn::Stays => None,
        };
        let gone: Vec<MadeOutfit> = self.all.extract_if(.., |ped, one| goes(*ped, one)).filter_map(|(_, one)| held(one)).collect();
        if let Some(calls) = ClothesCalls::of(base, rvas).filter(|_| !gone.is_empty()) {
            gone.iter().for_each(|what| (calls.give_back)(what.recipe));
        }
    }

    fn one_took(&mut self, since: Instant) {
        self.takes.took(since);
        self.one_us = self.one_us.max(since.elapsed().as_secs_f32() * 1e6);
    }

    /// Whoever waits for the title is dressed once it has loaded all, as many as there is time for.
    fn puts_on(&mut self, base: u64, rvas: &RvaTable, began: Instant) {
        let Some(calls) = ClothesCalls::of(base, rvas) else { return };
        let wait: Vec<u64> = self.all.iter().filter(|(_, one)| matches!(one.puts, PutsOn::Loads(..))).map(|(ped, _)| *ped).collect();
        // (Only who is dressed takes time. One who waits does not take the turn of the others.)
        let mut first = true;
        for ped in wait {
            if !self.takes.has_time(began, first, CLOTHED_US) {
                break;
            }
            let Some(one) = self.all.get_mut(&ped) else { continue };
            let PutsOn::Loads(mut what, left) = one.puts else { continue };
            // (One the title is not done with, or takes away, waits.)
            if !person_is_all_there(base, rvas, ped, one.number) {
                continue;
            }
            let since = Instant::now();
            if (calls.is_loaded)(&what.outfit) != 0 {
                let (a, b) = (AlignedZero32::default(), AlignedZero32::default());
                if (calls.wear)(ped, &what.outfit, 2, std::ptr::null(), &a, &b) != 0 {
                    one.puts = PutsOn::On(what);
                    self.put_on += 1;
                    self.one_took(since);
                    first = false;
                    continue;
                }
            }
            let left = left.saturating_sub(1);
            if left == 0 {
                (calls.give_back)(what.recipe);
                one.puts = PutsOn::Stays;
                continue;
            }
            if let Some(detail) = less_detail(left, what.outfit[0x0a]) {
                what.outfit[0x0a] = detail;
            }
            one.puts = PutsOn::Loads(what, left);
        }
    }

    /// Those of whom the host said what they wear have it put together, the nearest first, as many as there is time and room
    /// for.
    fn puts_together(&mut self, base: u64, rvas: &RvaTable, began: Instant) {
        self.full_for = self.full_for.saturating_sub(1);
        if self.full_for != 0 {
            return;
        }
        let mut left = None;
        let loads = |puts: PutsOn| usize::from(matches!(puts, PutsOn::Loads(..)));
        let mut loading: usize = self.all.values().map(|one| loads(one.puts)).sum();
        let mut held = loading + self.all.values().filter(|one| matches!(one.puts, PutsOn::On(_))).count();
        let mut first = true;
        for i in 0..self.wanted.len() {
            let ToClothe { who, model, ped, .. } = self.wanted[i];
            if held >= CLOTHED_MOST || loading >= LOADING_AT_ONCE || !self.takes.has_time(began, first, CLOTHED_US) {
                break;
            }
            let number = if ped > 0x10000 { entity_number(rvas, ped) } else { 0 };
            let known = self.all.get(&ped).copied();
            // (What is held for another who had that place goes at the next look. Who got out of a car is the same one.)
            if number == 0 || known.is_some_and(|one| one.puts != PutsOn::Nothing || one.number != number) {
                continue;
            }
            let Some(like) = crate::coop::leonida_clothes_of(who) else { continue };
            let since = Instant::now();
            let mut one = Clothed { number, who, whole: person_is_all_there(base, rvas, ped, number), puts: PutsOn::Nothing };
            if one.whole && known.is_some_and(|one| one.whole) {
                let left = left.get_or_insert_with(|| recipes_left(base, rvas));
                let puts = if *left == 0 { Err(NotMade::NoRoom) } else { self.clothe(base, rvas, (ped, model), &like) };
                let Ok(puts) = puts else {
                    // (That passes: they are dressed later, and it is not their fault.)
                    (self.full_for, self.no_room) = (ROOM_LOOKED_FOR_AFTER, self.no_room + 1);
                    break;
                };
                one.puts = puts;
                *left -= loads(one.puts);
                (held, loading) = (held + loads(one.puts), loading + loads(one.puts));
                self.one_took(since);
                // (Nor does one who is still being made.)
                first = false;
            }
            self.all.insert(ped, one);
        }
    }

    fn clothe(&mut self, base: u64, rvas: &RvaTable, (ped, model): (u64, u64), like: &Clothes) -> Result<PutsOn, NotMade> {
        // (Another model has other pieces; and one of this game's own world is as they were.)
        let is_theirs = like.model == model && read_entity_model_hash64(ped) == model && made_here(rvas, ped);
        if !is_theirs || like.pieces.is_empty() || is_ped_dead_safe(base, rvas, ped) || !ped_has_metaped(base, rvas, ped) {
            return Ok(PutsOn::Stays);
        }
        let pieces = pieces_known(base, rvas, ped, &like.pieces);
        self.left_out += like.pieces.len() - pieces.len();
        if pieces.len() * 4 < like.pieces.len() * KNOWN_QUARTERS {
            return Ok(PutsOn::Stays);
        }
        match put_together(base, rvas, like, &pieces) {
            Ok(what) => Ok(PutsOn::Loads(what, LOADED_WITHIN)),
            Err(NotMade::WouldNot) => Ok(PutsOn::Stays),
            Err(NotMade::NoRoom) => Err(NotMade::NoRoom),
        }
    }

    /// A line every ten seconds.
    fn say(&mut self, now_ms: u64) {
        if self.all.is_empty() || now_ms.saturating_sub(self.said_ms) < WORLD_SAID_MS {
            return;
        }
        let many = |is: fn(&PutsOn) -> bool| self.all.values().filter(|one| is(&one.puts)).count();
        tracing::info!(
            "online, the host's people in the host's clothes: {} wear what they do there, {} wait for the title, {} stay as \
             the title made them; {} were dressed since the last line, {} pieces are not in this game, {} times the title had \
             no room for another; {} us an update at most, {:.0} for one of them",
            many(|puts| matches!(puts, PutsOn::On(_))), many(|puts| matches!(puts, PutsOn::Loads(..))), many(|puts| *puts == PutsOn::Stays),
            self.put_on, self.left_out, self.no_room, self.took_us, self.one_us,
        );
        (self.said_ms, self.put_on, self.left_out, self.no_room, self.took_us, self.one_us) = (now_ms, 0, 0, 0, 0, 0.0);
    }
}

/// Of the host's people those whose outfit has no key by the host's word, on foot and in their seats: whom a player has to
/// do with first, then the nearest.
fn who_is_to_be_clothed(base: u64, rvas: &RvaTable, slots: &[CoopWorldSyncSlot], player: [f32; 3]) -> Vec<ToClothe> {
    let pins = pinned_now();
    let away = |net_id: u32, at: [f32; 3]| if pins.binary_search(&net_id).is_ok() { -1.0 } else { on_the_map(at, player) };
    let on_foot = slots.iter().filter(|s| !s.is_veh && !s.is_mission && s.outfit_hash == 0 && s.model_hash != 0 && !s.last_dead);
    let on_foot = on_foot.map(|s| {
        ToClothe { away: away(s.net_id, s.target_pos), who: LookOf::itself(s.net_id), model: s.model_hash, ped: s.ent_ptr }
    });
    let mut all: Vec<ToClothe> = on_foot.collect();
    let mut seated: Vec<(u32, u8, u64)> = drivers_here().iter().map(|d| (d.0, 0, d.2)).collect();
    seated.extend(passengers().iter().map(|p| (p.0, p.2, p.3)));
    for (net_id, seat, ped) in seated {
        let said = crate::coop::leonida_riders_of(net_id).unwrap_or_default().into_iter().find(|r| r.seat == seat && r.outfit == 0);
        let Some(said) = said.filter(|_| trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, ped)) else { continue };
        if let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(ped, rvas) {
            all.push(ToClothe { away: away(net_id, at), who: LookOf { net_id, seat: Some(seat) }, model: said.model, ped });
        }
    }
    all.sort_by(|a, b| a.away.total_cmp(&b.away));
    all
}

/// Whether somebody just made for the host, who tells what its people wear, has an outfit on already.
fn keeps_what_they_have(base: u64, rvas: &RvaTable, ped: u64) -> bool {
    crate::coop::leonida_host_tells_clothes() && outfit_worn(base, rvas, entity_number(rvas, ped)) != WearsOutfit::None
}

/// One of the host's people was just made here: they are not seen before they wear what they do there, for a moment, if that
/// has no key and this host says it.
fn waits_for_their_clothes(base: u64, rvas: &RvaTable, slot: &CoopWorldSyncSlot, player: [f32; 3]) {
    let tells = crate::coop::leonida_host_tells_clothes() && others_are_dressed() && has_metaped_composer_rvas(rvas);
    let as_made = || {
        let said = crate::coop::leonida_clothes_of(LookOf::itself(slot.net_id));
        said.is_some_and(|like| like.pieces.is_empty() || like.model != slot.model_hash)
    };
    if !tells || slot.outfit_hash != 0 || slot.pending_dead || near(slot.target_pos, player, UNCLOTHED_FROM_M) || as_made() {
        return;
    }
    apply_entity_visible_native(base, rvas, slot.ent_ptr, false);
    UNCLOTHED.lock().unwrap_or_else(|e| e.into_inner()).push((slot.ent_ptr, entity_number(rvas, slot.ent_ptr), hook_monotonic_ms()));
}

/// Whoever was out of sight is seen: dressed, not to be dressed, or after a while all the same.
fn show_the_clothed(base: u64, rvas: &RvaTable, all: Option<&Clothing>, now_ms: u64) {
    let mut seen = Vec::new();
    UNCLOTHED.lock().unwrap_or_else(|e| e.into_inner()).retain(|&(ped, number, since_ms)| {
        if !still_stands(base, rvas, ped, number) {
            return false;
        }
        let one = all.and_then(|all| all.all.get(&ped)).filter(|one| one.number == number);
        let done = one.is_some_and(|one| matches!(one.puts, PutsOn::On(_) | PutsOn::Stays));
        let waits = !done && all.is_some() && now_ms.saturating_sub(since_ms) < UNCLOTHED_MOST_MS;
        if !waits {
            seen.push(ped);
        }
        waits
    });
    seen.into_iter().for_each(|ped| apply_entity_visible_native(base, rvas, ped, true));
}

/// Whose outfit has a key by the host's answer has it from now on: who is not made yet is made in it.
fn have_their_key(slots: &mut [CoopWorldSyncSlot]) {
    for slot in slots.iter_mut().filter(|s| !s.is_veh && !s.is_mission && s.outfit_hash == 0 && s.ent_ptr <= 0x10000) {
        let said = crate::coop::leonida_clothes_of(LookOf::itself(slot.net_id));
        if let Some(said) = said.filter(|said| said.pieces.is_empty() && said.model == slot.model_hash) {
            slot.outfit_hash = said.outfit;
        }
    }
}

/// At each update of a guest's: the host's people here are dressed as they are at the host's.
fn clothe_the_hosts_people(base: u64, rvas: &RvaTable, slots: &mut [CoopWorldSyncSlot], player: [f32; 3]) {
    let (now_ms, began) = (hook_monotonic_ms(), Instant::now());
    let mut all = CLOTHING.lock().unwrap_or_else(|e| e.into_inner());
    let tells = crate::coop::leonida_named_by_the_host() && crate::coop::leonida_clothes_are_told();
    if !tells || !others_are_dressed() || !has_metaped_composer_rvas(rvas) {
        // (In a mission that is shared the host names nobody: of who goes meanwhile nothing is held either.)
        if let Some(all) = all.as_mut() {
            all.turn = all.turn.wrapping_add(1);
            if all.turn % LOOKED_FOR_AT == 1 {
                all.lets_go(base, rvas, |ped, one| !still_stands(base, rvas, ped, one.number));
            }
        }
        show_the_clothed(base, rvas, None, now_ms);
        return;
    }
    let all = all.get_or_insert_default();
    all.turn = all.turn.wrapping_add(1);
    if all.turn % LOOKED_FOR_AT == 1 {
        all.lets_go(base, rvas, |ped, one| !still_stands(base, rvas, ped, one.number));
        have_their_key(slots);
        all.wanted = who_is_to_be_clothed(base, rvas, slots, player);
        all.ask(now_ms);
    }
    // (While the title loads, no outfit is waited for: it would be given up.)
    if COOP_TRANSITION_SETTLE_TICKS.load(Ordering::Relaxed) != 45 {
        all.puts_on(base, rvas, began);
        all.puts_together(base, rvas, began);
    }
    show_the_clothed(base, rvas, Some(all), now_ms);
    all.took_us = all.took_us.max(began.elapsed().as_micros());
    all.say(now_ms);
}

/// The session is over: nothing is held for its people any more.
fn let_go_of_their_clothes(base: u64, rvas: &RvaTable) {
    if let Some(mut all) = CLOTHING.lock().unwrap_or_else(|e| e.into_inner()).take() {
        all.lets_go(base, rvas, |_, _| true);
    }
    show_the_clothed(base, rvas, None, 0);
}

#[cfg(test)]
mod leonida_clothes_tests {
    use super::fake_title::{self, BASE, Kind, Title, title};
    use super::*;
    use menyoo_mp_proto::clothes::ClothesPacket;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];
    pub(super) const MODEL: u64 = 0xBEEF;
    /// A piece no game has.
    const UNKNOWN: u32 = 0xDEAD_BEEF;
    const ROOM: usize = 192;

    /// The tests' title's pool, as the title has it.
    #[repr(C, align(8))]
    struct Pool {
        _before: u32,
        many: u32,
        all: [[u8; RECIPE_LONG]; ROOM],
    }
    static POOL: OnceLock<usize> = OnceLock::new();
    static USED: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    static IN_THE_MAKING: Mutex<Option<Clothes>> = Mutex::new(None);
    /// Who wears what: `(their number, how the title names it)`. The title has loaded all or nothing. And whom it dressed.
    static WORN: Mutex<Vec<(u32, [u8; 12])>> = Mutex::new(Vec::new());
    pub(super) static LOADED: AtomicBool = AtomicBool::new(true);
    /// The details that no piece here has, and never will.
    static HAS_NOT: AtomicU8 = AtomicU8::new(0);
    static DRESSED: Mutex<Vec<u64>> = Mutex::new(Vec::new());
    /// What the title was asked to load: which outfit, and in which of its four lists it has written that down, by the finest
    /// detail that was asked for. An outfit is wanted for as long as it is in one of them.
    static ASKED: Mutex<Vec<([u8; 8], u8)>> = Mutex::new(Vec::new());
    /// How often the title was made to load all there is to load, at once.
    static STOOD_STILL: AtomicU32 = AtomicU32::new(0);

    /// In which list the title writes that down.
    fn finest(details: u8) -> u8 {
        [8, 4, 2].into_iter().find(|one| details & one != 0).unwrap_or(1)
    }

    fn pool() -> *mut Pool {
        let new = || Box::leak(Box::new(Pool { _before: 0, many: ROOM as u32, all: [[0; RECIPE_LONG]; ROOM] })) as *mut Pool as usize;
        *POOL.get_or_init(new) as *mut Pool
    }

    fn at_recipe(recipe: u32) -> u64 {
        // SAFETY: a block of the tests that is never freed, one test at a time.
        unsafe { &raw mut (*pool()).all[(recipe & 0xFFFF) as usize] as u64 }
    }

    fn put<T: Copy>(at: u64, off: usize, what: T) {
        assert!(trainer::safe_write::<T>(at as usize + off, what));
    }

    extern "system" fn nothing(_: *mut u8) {}
    extern "system" fn begins(recipe: *mut u32, _: *mut u8, _: u8) {
        let mut used = USED.lock().unwrap();
        let goes = |i: u32| trainer::safe_read::<u8>(at_recipe(i) as usize + RECIPE_GOES) == Some(1);
        let free = (0..ROOM as u32).find(|i| !used.contains(i) && !goes(*i));
        used.extend(free);
        free.into_iter().for_each(|i| put(at_recipe(i), RECIPE_TAKEN, 1u8));
        *IN_THE_MAKING.lock().unwrap() = Some(Clothes::default());
        // SAFETY: where the title is told to put it.
        unsafe { *recipe = free.map_or(0xFFFF, |i| 0x3_0000 | i) };
    }
    extern "system" fn given_back(recipe: u32) {
        let mut used = USED.lock().unwrap();
        assert!(used.contains(&(recipe & 0xFFFF)), "it was held");
        // As the title has it: what was asked for in all its details is taken back, once, and nothing else. An outfit that is
        // still wanted keeps its place for ever.
        let at = at_recipe(recipe);
        if trainer::safe_read::<u8>(at as usize + RECIPE_HELD) == Some(1) {
            let name = trainer::safe_read::<[u8; 8]>(at as usize).unwrap();
            let mut asked = ASKED.lock().unwrap();
            if let Some(i) = asked.iter().position(|one| *one == (name, 8)) {
                asked.remove(i);
            }
            if asked.iter().any(|one| one.0 == name) {
                return;
            }
        }
        put(at, 0, [0u8; RECIPE_LONG]);
        used.retain(|i| *i != recipe & 0xFFFF);
    }
    /// What the title has on every recipe as soon as it is begun.
    fn on_every_one() -> ClothesList {
        (0xA11, vec![0x5E1F])
    }
    extern "system" fn emptied(recipe: u32) {
        let (at, (key, values)) = (at_recipe(recipe), on_every_one());
        put(at, RECIPE_KEYS.0, leaked(vec![[u64::from(key), 1 << 32 | 1, leaked(values)]]));
        put(at, RECIPE_KEYS.1, 1u16);
        put(at, RECIPE_NUMBERS.1, 0u16);
        IN_THE_MAKING.lock().unwrap().as_mut().unwrap().keys = vec![on_every_one()];
    }
    /// The title has one list of a key: another goes behind it.
    fn adds(lists: &mut Vec<ClothesList>, key: u32, more: Vec<u32>) {
        match lists.iter_mut().find(|list| list.0 == key) {
            Some(list) => list.1.extend(more),
            None => lists.push((key, more)),
        }
    }
    extern "system" fn has_outfit(_: u8, _: u32) -> u64 {
        0x20_0000
    }
    extern "system" fn recipe_at(recipe: u32) -> u64 {
        at_recipe(recipe)
    }
    extern "system" fn takes_piece(piece: *const [u32; 2], _: u32, _: u8, _: u8) -> u8 {
        // SAFETY: what the title is given.
        let piece = unsafe { *piece };
        assert_ne!(piece[0], UNKNOWN);
        IN_THE_MAKING.lock().unwrap().as_mut().unwrap().pieces.push(piece);
        1
    }
    fn copy_of(list: *const AtArray16Mut) -> Vec<u32> {
        // SAFETY: as above.
        unsafe { std::slice::from_raw_parts((*list).ptr, (*list).len as usize).to_vec() }
    }
    extern "system" fn takes_keys(key: u32, list: *const AtArray16Mut, _: u32) {
        adds(&mut IN_THE_MAKING.lock().unwrap().as_mut().unwrap().keys, key, copy_of(list));
    }
    extern "system" fn takes_numbers(key: u32, list: *const AtArray16Mut, _: u32) {
        adds(&mut IN_THE_MAKING.lock().unwrap().as_mut().unwrap().numbers, key, copy_of(list));
    }
    fn leaked<T: Clone>(of: Vec<T>) -> u64 {
        Box::leak(of.into_boxed_slice()).as_ptr() as u64
    }
    extern "system" fn finished(at: u64) -> u8 {
        let made = IN_THE_MAKING.lock().unwrap().take().unwrap();
        let lists = |lists: &[ClothesList]| {
            let one = |(key, values): &ClothesList| [u64::from(*key), (values.len() as u64) << 32 | values.len() as u64, leaked(values.clone())];
            (leaked(lists.iter().flat_map(one).collect::<Vec<u64>>()), lists.len() as u16)
        };
        for ((place, many), of) in [(RECIPE_KEYS, &made.keys), (RECIPE_NUMBERS, &made.numbers)] {
            let (list, long) = lists(of);
            put(at, place, list);
            put(at, many, long);
        }
        put(at, RECIPE_PIECES.0, leaked(made.pieces.clone()));
        put(at, RECIPE_PIECES.1, made.pieces.len() as u32);
        put(at, 0, [0x7000_0000 | at as u32, 0x77, 3u32]);
        put(at, RECIPE_DONE, 1u8);
        1
    }
    extern "system" fn loads(
        made: *mut AlignedZero32, outfit: *const [u8; 12], _: u8, vector: *const AlignedZero32, a: *const AlignedZero32, b: *const AlignedZero32,
    ) {
        assert!([made.cast_const(), vector, a, b].iter().all(|at| *at as usize % 16 == 0), "this is where the game ended");
        // SAFETY: what the title is given.
        let outfit = unsafe { *outfit };
        ASKED.lock().unwrap().push((outfit[..8].try_into().unwrap(), finest(outfit[0x0a])));
    }
    extern "system" fn has_loaded(outfit: *const [u8; 12]) -> u8 {
        // SAFETY: as above.
        let details = unsafe { (*outfit)[0x0a] };
        u8::from(LOADED.load(Ordering::SeqCst) && details & HAS_NOT.load(Ordering::SeqCst) == 0)
    }
    extern "system" fn is_put_on(ped: u64, outfit: *const [u8; 12], how: u8, _: *const u8, _: *const AlignedZero32, _: *const AlignedZero32) -> u8 {
        assert!(how == 2 && fake_title::has_all_parts(ped), "the title follows their parts without looking");
        // SAFETY: as above.
        WORN.lock().unwrap().push((fake_title::number(ped), unsafe { *outfit }));
        DRESSED.lock().unwrap().push(ped);
        1
    }
    extern "system" fn loads_all_now(_: *const [u8; 12]) {
        STOOD_STILL.fetch_add(1, Ordering::SeqCst);
    }
    extern "system" fn has_piece(_: u8, piece: u32, _: u32) -> u8 {
        u8::from(piece != UNKNOWN)
    }
    /// The part of a character with their clothes, as `leonida_wears.rs` reads it.
    extern "system" fn clothes_part(number: u32) -> u64 {
        let on = WORN.lock().unwrap().iter().rev().find(|w| w.0 == number).map(|w| w.1);
        let mut outfit = vec![0u8; 0x400];
        if let Some(on) = on {
            outfit[OUTFIT_KEY as usize..][..12].copy_from_slice(&on);
        }
        let list = leaked(vec![leaked(outfit)]);
        let mut part = vec![0u64; 0x60];
        part[OUTFITS as usize / 8] = list;
        let part = leaked(part);
        put(part, OUTFITS_ON as usize, u32::from(on.is_some()));
        part
    }

    pub(super) fn street() -> Title {
        let mut t = title();
        let of = |f: *const ()| f as u64 - BASE;
        let none = of(nothing as *const ());
        t.table.g_metaped_composer_lock = none;
        t.table.fn_metaped_lock_acquire = none;
        t.table.fn_metaped_lock_release = none;
        t.table.fn_metaped_composer_alloc = of(begins as *const ());
        t.table.fn_metaped_composer_release = of(given_back as *const ());
        t.table.fn_metaped_composer_clear = of(emptied as *const ());
        t.table.fn_metaped_composer_lookup = of(recipe_at as *const ());
        t.table.fn_metaped_composer_add_item = of(takes_piece as *const ());
        t.table.fn_metaped_composer_add_hash_tag = of(takes_keys as *const ());
        t.table.fn_metaped_composer_add_int_tag = of(takes_numbers as *const ());
        t.table.fn_metaped_composer_finalize = of(finished as *const ());
        t.table.fn_request_metaped_handle_stream = of(loads as *const ());
        t.table.fn_is_metaped_handle_loaded = of(has_loaded as *const ());
        t.table.fn_apply_metaped_item_direct = of(is_put_on as *const ());
        t.table.fn_pin_outfit_record = of(loads_all_now as *const ());
        STOOD_STILL.store(0, Ordering::SeqCst);
        t.table.fn_metaped_validate_item_var = of(has_piece as *const ());
        t.table.fn_metaped_lookup_outfit_meta = of(has_outfit as *const ());
        t.table.fn_get_ped_metaped_comp = of(clothes_part as *const ());
        t.table.fn_get_ped_metaped_data = of(clothes_part as *const ());
        // SAFETY: a place in the block that is never freed.
        t.table.g_metaped_composer_pool_cap = unsafe { &raw const (*pool()).many as u64 } - BASE;
        // SAFETY: as above.
        unsafe { (*pool()).all = [[0; RECIPE_LONG]; ROOM] };
        [&USED].into_iter().for_each(|all| all.lock().unwrap().clear());
        (WORN.lock().unwrap().clear(), DRESSED.lock().unwrap().clear(), ASKED.lock().unwrap().clear());
        (LOADED.store(true, Ordering::SeqCst), HAS_NOT.store(0, Ordering::SeqCst));
        COOP_TRANSITION_SETTLE_TICKS.store(0, Ordering::SeqCst);
        *CLOTHING.lock().unwrap() = None;
        UNCLOTHED.lock().unwrap().clear();
        crate::coop::leonida_forget_looks_for_tests();
        crate::coop::leonida_the_hosts_streets_for_tests(true);
        crate::coop::leonida_named_for_tests(&[], &[]);
        crate::coop::leonida_clothes_on_for_tests();
        t
    }

    pub(super) fn over() {
        *CLOTHING.lock().unwrap() = None;
        UNCLOTHED.lock().unwrap().clear();
        crate::coop::leonida_the_hosts_streets_for_tests(false);
        crate::coop::leonida_forget_named_for_tests();
        crate::coop::leonida_forget_looks_for_tests();
    }

    fn at(away: f32) -> [f32; 3] {
        [HERE[0] + away, HERE[1], HERE[2]]
    }

    /// An outfit put together of so many pieces, for the host's `net_id`.
    fn outfit(net_id: u32, pieces: u32) -> Clothes {
        Clothes {
            net_id,
            model: MODEL,
            pieces: (1..=pieces).map(|i| [net_id << 8 | i, 0x44]).collect(),
            keys: vec![(0xB28C, vec![0xE1, 0xE2]), (0xFB24, vec![net_id])],
            numbers: vec![(0x3719, vec![128, 3, 7])],
            ..Clothes::default()
        }
    }

    /// Somebody made here for the host's `net_id`, as far away as said.
    fn somebody(t: &Title, net_id: u32, away: f32) -> CoopWorldSyncSlot {
        let mut slot = leonida_streets_tests::slot(net_id, at(away));
        (slot.is_veh, slot.model_hash) = (false, MODEL);
        slot.ent_ptr = t.make(Kind::Ped, at(away));
        fake_title::set_model(slot.ent_ptr, MODEL);
        note_made(&t.table, slot.ent_ptr);
        waits_for_their_clothes(BASE, &t.table, &slot, HERE);
        slot
    }

    /// What somebody wears here: pieces and lists.
    pub(super) fn worn(t: &Title, ped: u64) -> Option<Clothes> {
        match outfit_worn(BASE, &t.table, fake_title::number(ped)) {
            WearsOutfit::PutTogether(goes_by) => recipe_of(BASE, &t.table, goes_by),
            _ => None,
        }
    }

    /// A number of updates, long enough for whom the title makes to be all there.
    fn updates(t: &Title, slots: &mut [CoopWorldSyncSlot], many: usize) {
        (0..many).for_each(|_| clothe_the_hosts_people(BASE, &t.table, slots, HERE));
    }

    /// Somebody at the host's wears an outfit put together: as it is read there, sent and heard, their double here wears the
    /// same pieces in the same variations, with the same lists over them; and is not seen before.
    #[test]
    fn somebody_wears_here_what_they_wear_there() {
        let t = street();
        t.player(HERE);
        let theirs = t.make(Kind::Ped, at(30.0));
        fake_title::set_model(theirs, MODEL);
        let number = fake_title::number(theirs);
        let made = put_together(BASE, &t.table, &outfit(number, 31), &outfit(number, 31).pieces).unwrap();
        WORN.lock().unwrap().push((number, made.outfit));
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = Some([(number, (false, theirs, number))].into_iter().collect());
        let mut told = LooksTold::default();
        told.asked(9, &[LookOf::itself(number), LookOf::itself(number + 900)]);
        let mut answers = LookAnswers::default();
        // (As many updates as it takes: one of them does what there is time for.)
        for _ in 0..3 {
            let more = told.answers(BASE, &t.table, 9, 1_000, Instant::now());
            answers.people.extend(more.people);
            answers.cars.extend(more.cars);
        }
        let mut said = outfit(number, 31);
        said.keys.insert(0, on_every_one());
        assert!(answers.people == [said] && answers.cars.is_empty() && told.due.is_empty(), "{answers:?}");
        let heard = ClothesPacket::decode(&ClothesPacket::of(1, &answers.people)[0].encode()).unwrap();
        crate::coop::leonida_clothes_for_tests(outfit(1, 1));
        LOADED.store(false, Ordering::SeqCst);
        let mut slots = [somebody(&t, number, 40.0)];
        let ped = slots[0].ent_ptr;
        assert!(!fake_title::is_there_for_all(ped)[1], "not in whatever the title gives them");
        updates(&t, &mut slots, 1);
        assert_eq!(crate::coop::leonida_asked_for_tests(), [LookOf::itself(number)]);
        heard.people.into_iter().for_each(crate::coop::leonida_clothes_for_tests);
        updates(&t, &mut slots, 20);
        assert!(worn(&t, ped).is_none() && !fake_title::is_there_for_all(ped)[1], "the title loads");
        LOADED.store(true, Ordering::SeqCst);
        updates(&t, &mut slots, 1);
        assert_eq!(worn(&t, ped), worn(&t, theirs));
        assert_eq!(worn(&t, ped).unwrap().pieces, outfit(number, 31).pieces);
        assert!(fake_title::is_there_for_all(ped)[1], "seen, as they are there");
        // Nothing more is asked of the title, and it never stood still for it.
        updates(&t, &mut slots, 100);
        assert_eq!((DRESSED.lock().unwrap().as_slice(), STOOD_STILL.load(Ordering::SeqCst)), (&[ped][..], 0));
        // They go, and what was held for them goes back to the title.
        CLOTHING.lock().unwrap().as_mut().unwrap().takes = LookTakes::default();
        fake_title::remove(ped);
        updates(&t, &mut slots, 4);
        assert_eq!(USED.lock().unwrap().len(), 1, "the host's own is not ours");
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = None;
        over();
    }

    /// Without `LEONIDA_ONLINE_CLOTHES=1`: nobody asks for them, nobody is dressed or waited for, and a host says nothing.
    #[test]
    fn unless_it_is_asked_for_they_stay_as_the_title_made_them() {
        let t = street();
        t.player(HERE);
        let theirs = t.make(Kind::Ped, at(30.0));
        fake_title::set_model(theirs, MODEL);
        let number = fake_title::number(theirs);
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = Some([(number, (false, theirs, number))].into_iter().collect());
        crate::coop::leonida_clothes_for_tests(outfit(1, 5));
        SAY_YES.take();
        let mut slots = [somebody(&t, 1, 40.0), somebody(&t, 2, 41.0)];
        assert!(slots.iter().all(|s| fake_title::is_there_for_all(s.ent_ptr)[1]), "nobody is waited for");
        updates(&t, &mut slots, 40);
        assert!(crate::coop::leonida_asked_for_tests().is_empty() && USED.lock().unwrap().is_empty());
        let answers = |told: &mut LooksTold| {
            told.asked(9, &[LookOf::itself(number)]);
            told.answers(BASE, &t.table, 9, 1_000, Instant::now()).people.len()
        };
        assert_eq!(answers(&mut LooksTold::default()), 0);
        assert!(CLOTHING.lock().unwrap().is_none(), "nothing of it runs, nor says anything in the log");
        crate::coop::leonida_clothes_on_for_tests();
        updates(&t, &mut slots, 12);
        assert_eq!((DRESSED.lock().unwrap().len(), answers(&mut LooksTold::default())), (1, 1), "it was that alone");
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = None;
        over();
    }

    /// What a host says that is not honest: the outfit it names as the one below is not written down, or the title would go
    /// from one to the next without an end. A list the title has on it already gets no longer than there is room for.
    #[test]
    fn a_host_cannot_have_the_title_go_round_in_circles_or_run_over() {
        let t = street();
        let (own, _) = on_every_one();
        let like = Clothes { outfit: 0xCAFE, keys: vec![(own, (1..=32).collect())], ..outfit(1, 5) };
        let made = put_together(BASE, &t.table, &like, &like.pieces).unwrap();
        let at = at_recipe(made.recipe) as usize;
        assert_eq!(trainer::safe_read::<u32>(at + RECIPE_OVER), Some(0));
        let recipe = all_at(at, 1, RECIPE_LONG).unwrap();
        assert_eq!(lists_in(&recipe, RECIPE_KEYS)[0].1.len(), 32);
        over();
    }

    /// The host's list stops, as in a mission that is shared: nobody more is dressed, who is keeps it on, and of who goes
    /// nothing is held.
    #[test]
    fn when_the_hosts_list_stops_nothing_is_held_of_who_goes() {
        let t = street();
        (1..=3).for_each(|id| crate::coop::leonida_clothes_for_tests(outfit(id, 5)));
        let mut slots = [somebody(&t, 1, 40.0), somebody(&t, 2, 41.0)];
        updates(&t, &mut slots, 12);
        assert_eq!((DRESSED.lock().unwrap().len(), USED.lock().unwrap().len()), (2, 2));
        crate::coop::leonida_the_hosts_streets_for_tests(false);
        let mut slots = [slots[0].clone(), somebody(&t, 3, 42.0)];
        fake_title::remove(slots[0].ent_ptr);
        updates(&t, &mut slots, 12);
        assert_eq!((DRESSED.lock().unwrap().len(), USED.lock().unwrap().len()), (2, 1));
        assert!(fake_title::is_there_for_all(slots[1].ent_ptr)[1], "nobody is waited for");
        over();
    }

    /// The title's pool is not for the host's people alone. With three quarters of it taken, by whomever, nobody more is
    /// dressed; they stay as they are until there is room, and are not given up.
    #[test]
    fn with_no_room_at_the_titles_they_are_dressed_later() {
        let t = street();
        let others = |many: std::ops::Range<u32>, taken: bool| {
            let mut used = USED.lock().unwrap();
            used.retain(|i| !many.contains(i));
            many.clone().filter(|_| taken).for_each(|i| used.push(i));
            many.for_each(|i| put(at_recipe(i), RECIPE_TAKEN, u8::from(taken)));
        };
        (1..=8).for_each(|id| crate::coop::leonida_clothes_for_tests(outfit(id, 5)));
        let mut slots: Vec<_> = (1..=8).map(|id| somebody(&t, id, 20.0 + id as f32)).collect();
        others(0..140, true);
        updates(&t, &mut slots, 200);
        assert_eq!((DRESSED.lock().unwrap().len(), USED.lock().unwrap().len()), (4, 144), "a quarter is left to the others");
        std::thread::sleep(std::time::Duration::from_millis(UNCLOTHED_MOST_MS));
        updates(&t, &mut slots, 1);
        assert!(slots.iter().all(|s| fake_title::is_there_for_all(s.ent_ptr)[1]), "all of them are seen meanwhile");
        // One that is given back and still wanted is not free either.
        others(0..3, false);
        put(at_recipe(0), RECIPE_GOES, 1u8);
        updates(&t, &mut slots, ROOM_LOOKED_FOR_AFTER as usize * 2);
        assert_eq!(DRESSED.lock().unwrap().len(), 6);
        others(3..140, false);
        updates(&t, &mut slots, ROOM_LOOKED_FOR_AFTER as usize * 2);
        assert_eq!(DRESSED.lock().unwrap().len(), 8);
        assert!(CLOTHING.lock().unwrap().as_ref().unwrap().no_room >= 2, "and that is said");
        over();
    }

    /// An outfit that does not load is given up, and the title is left with nothing of it; one whose pieces have none for far
    /// away is worn without. Either is asked for once: the title writes each question down, and takes back but one.
    #[test]
    fn an_outfit_that_never_loads_leaves_nothing_behind() {
        let t = street();
        (1..=2).for_each(|id| crate::coop::leonida_clothes_for_tests(outfit(id, 5)));
        LOADED.store(false, Ordering::SeqCst);
        let mut slots = [somebody(&t, 1, 40.0)];
        updates(&t, &mut slots, 40);
        assert_eq!((USED.lock().unwrap().len(), ASKED.lock().unwrap().len()), (1, 1), "it is waited for");
        updates(&t, &mut slots, usize::from(LOADED_WITHIN));
        assert_eq!((USED.lock().unwrap().len(), ASKED.lock().unwrap().len()), (0, 0), "nothing is held or wanted any more");
        assert!(DRESSED.lock().unwrap().is_empty() && fake_title::is_there_for_all(slots[0].ent_ptr)[1]);
        LOADED.store(true, Ordering::SeqCst);
        HAS_NOT.store(8, Ordering::SeqCst);
        let mut slots = [somebody(&t, 2, 40.0)];
        updates(&t, &mut slots, usize::from(LOADED_WITHIN));
        assert_eq!(*DRESSED.lock().unwrap(), [slots[0].ent_ptr]);
        fake_title::remove(slots[0].ent_ptr);
        updates(&t, &mut slots, 4);
        assert_eq!((USED.lock().unwrap().len(), ASKED.lock().unwrap().len()), (0, 0));
        over();
    }

    /// Nobody is touched who is not all there, was there before this update alone, is dead, of another model, or of this
    /// game's own world. A piece this game does not have is left out; with too few left they stay as they are.
    #[test]
    fn who_is_not_to_be_dressed_is_not() {
        let t = street();
        let few = |known: usize| {
            let mut one = outfit(8, 8);
            one.pieces.iter_mut().skip(known).for_each(|piece| piece[0] = UNKNOWN);
            one
        };
        (1..=6).for_each(|id| crate::coop::leonida_clothes_for_tests(outfit(id, 4)));
        crate::coop::leonida_clothes_for_tests(Clothes { net_id: 7, ..few(6) });
        crate::coop::leonida_clothes_for_tests(few(5));
        crate::coop::leonida_clothes_for_tests(Clothes { net_id: 9, model: MODEL, ..Clothes::default() });
        let mut slots: Vec<_> = (1..=9).map(|id| somebody(&t, id, 20.0 + id as f32)).collect();
        let ped = |i: usize| slots[i - 1].ent_ptr;
        let all: Vec<u64> = (1..=9).map(ped).collect();
        fake_title::take_seating_part(all[0]);
        fake_title::mark_going(all[1]);
        fake_title::set_health_to(all[2], 0.0);
        fake_title::set_model(all[3], MODEL + 1);
        MADE_HERE.lock().unwrap().retain(|made| made.0 != all[4]);
        updates(&t, &mut slots, 1);
        assert!(DRESSED.lock().unwrap().is_empty() && USED.lock().unwrap().is_empty(), "the title has one update to itself with them");
        // (A game that labours: one is done at an update, and whoever is not all there does not take that turn.)
        for _ in 0..30 {
            CLOTHING.lock().unwrap().as_mut().unwrap().takes.one_us = 9_000.0;
            updates(&t, &mut slots, 1);
        }
        let mut dressed = DRESSED.lock().unwrap().clone();
        dressed.sort_unstable();
        let mut to_be = vec![all[5], all[6]];
        to_be.sort_unstable();
        assert_eq!(dressed, to_be);
        assert_eq!(worn(&t, all[6]).unwrap().pieces, few(6).pieces[..6]);
        assert_eq!(USED.lock().unwrap().len(), 2, "nothing is held for the others");
        // Of whom it is known that they stay as they are is seen; who waits for the title is after a while.
        assert!([3, 5, 7, 8].iter().all(|i| fake_title::is_there_for_all(all[*i])[1]));
        fake_title::give_seating_part(all[0]);
        updates(&t, &mut slots, 4);
        assert!(worn(&t, all[0]).is_some(), "once they are all there");
        // The session ends: all of it goes back.
        let_go_of_their_clothes(BASE, &t.table);
        assert!(USED.lock().unwrap().is_empty() && UNCLOTHED.lock().unwrap().is_empty());
        over();
    }

    /// Three hundred people who all wear such an outfit: the nearest are dressed first, some at an update, and never more
    /// than leaves the title its room. Who counts comes before all.
    #[test]
    fn the_nearest_are_dressed_first_and_the_title_keeps_its_room() {
        let t = street();
        pinned().all.clear();
        (1..=300).for_each(|id| crate::coop::leonida_clothes_for_tests(outfit(id, 5)));
        let mut slots: Vec<_> = (1..=200).rev().map(|id| somebody(&t, id, 20.0 + id as f32)).collect();
        pinned().all = vec![190];
        let of = |slots: &[CoopWorldSyncSlot], ped: u64| slots.iter().find(|s| s.ent_ptr == ped).unwrap().net_id;
        let first = (0..60).find_map(|_| {
            updates(&t, &mut slots, 1);
            Some(DRESSED.lock().unwrap().len()).filter(|n| *n > 0)
        });
        assert!(first.is_some());
        let first: Vec<u32> = DRESSED.lock().unwrap().iter().map(|ped| of(&slots, *ped)).collect();
        assert!(first.iter().all(|id| *id == 190 || *id as usize <= LOADING_AT_ONCE), "{first:?}");
        updates(&t, &mut slots, 1_500);
        let dressed: std::collections::BTreeSet<u32> = DRESSED.lock().unwrap().iter().map(|ped| of(&slots, *ped)).collect();
        assert_eq!((dressed.len(), USED.lock().unwrap().len()), (CLOTHED_MOST, CLOTHED_MOST));
        assert!(dressed.contains(&190) && (1..CLOTHED_MOST as u32).all(|id| dressed.contains(&id)), "{dressed:?}");
        pinned().all.clear();
        over();
    }

    /// Whose outfit has a key is told by it, and made in it here; and who rides is asked for by their seat, and dressed too.
    #[test]
    fn a_key_is_enough_where_there_is_one_and_who_rides_is_dressed_too() {
        let mut t = street();
        t.seats_people(0);
        t.player(HERE);
        let (walks, car, rides) = (t.make(Kind::Ped, at(30.0)), t.make(Kind::Vehicle, at(40.0)), t.make(Kind::Ped, at(40.0)));
        [walks, car, rides].into_iter().for_each(|one| fake_title::set_model(one, MODEL));
        t.seats(car, 4);
        t.sit(rides, car, 0);
        let mut key = [0u8; 12];
        key[..4].copy_from_slice(&0xCAFEu32.to_le_bytes());
        WORN.lock().unwrap().push((fake_title::number(walks), key));
        let made = put_together(BASE, &t.table, &outfit(5, 3), &outfit(5, 3).pieces).unwrap();
        WORN.lock().unwrap().push((fake_title::number(rides), made.outfit));
        let of = |one: u64, is_veh: bool| (fake_title::number(one), (is_veh, one, fake_title::number(one)));
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = Some([of(walks, false), of(car, true)].into_iter().collect());
        let net_id = fake_title::number(car);
        let wheel = LookOf { net_id, seat: Some(0) };
        assert!(clothes_of(BASE, &t.table, LookOf { net_id, seat: Some(1) }).is_none(), "nobody sits there");
        let said = clothes_of(BASE, &t.table, LookOf::itself(fake_title::number(walks))).unwrap().unwrap().0;
        assert!(said.outfit == 0xCAFE && said.pieces.is_empty(), "{said:?}");
        let theirs = clothes_of(BASE, &t.table, wheel).unwrap().unwrap().0;
        assert_eq!((theirs.net_id, theirs.seat, theirs.pieces.len()), (net_id, Some(0), 3));
        fake_title::take_parts(rides);
        assert_eq!(clothes_of(BASE, &t.table, wheel), Some(None), "not while the title is at them");
        // At the guest's: the first is not made yet.
        crate::coop::leonida_clothes_for_tests(Clothes { net_id: 70, ..said });
        crate::coop::leonida_clothes_for_tests(theirs);
        let mut slots = [leonida_streets_tests::slot(70, at(20.0))];
        (slots[0].is_veh, slots[0].model_hash, slots[0].ent_ptr) = (false, MODEL, 0);
        let double = t.make(Kind::Ped, at(45.0));
        fake_title::set_model(double, MODEL);
        note_made(&t.table, double);
        drivers_here().push((net_id, car, double));
        let rider = crate::coop::Rider { seat: 0, model: MODEL, outfit: 0 };
        crate::coop::leonida_riders_for_tests(net_id, vec![rider]);
        updates(&t, &mut slots, 12);
        assert_eq!(slots[0].outfit_hash, 0xCAFE);
        assert_eq!(worn(&t, double).unwrap().pieces, outfit(5, 3).pieces);
        drivers_here().clear();
        crate::coop::leonida_forget_riders_for_tests();
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = None;
        over();
    }

    /// Not a test: how long it takes with two hundred people around, each of thirty pieces, there and here.
    #[test]
    #[ignore = "a measure"]
    fn how_long_a_crowd_takes_to_dress() {
        let t = street();
        (1..=200).for_each(|id| crate::coop::leonida_clothes_for_tests(outfit(id, 30)));
        let mut slots: Vec<_> = (1..=200).map(|id| somebody(&t, id, 20.0 + id as f32)).collect();
        let mut took = Vec::new();
        for _ in 0..600 {
            let began = Instant::now();
            updates(&t, &mut slots, 1);
            took.push(began.elapsed().as_micros());
        }
        let last = took[500..].iter().sum::<u128>() / 100;
        println!("guest: {} us at most while they are dressed, {last} us once all are", took.iter().max().unwrap());
        let map = slots.iter().take(CLOTHED_MOST).map(|s| (fake_title::number(s.ent_ptr), (false, s.ent_ptr, fake_title::number(s.ent_ptr))));
        let map: std::collections::HashMap<_, _> = map.collect();
        let mut told = LooksTold::default();
        told.asked(9, &map.keys().map(|id| LookOf::itself(*id)).collect::<Vec<_>>());
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = Some(map);
        let (mut most, mut said) = (0, 0);
        for _ in 0..100 {
            let began = Instant::now();
            let answers = told.answers(BASE, &t.table, 9, 1_000, began);
            told.clothes_went_out(9, &answers.people, true);
            (most, said) = (most.max(began.elapsed().as_micros()), said + answers.people.len());
        }
        println!("host: {said} people said, {most} us an update at most");
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = None;
        over();
    }

    /// `LEONIDA_TITLE_EXE`: the title's own program, whose code is compared and not kept.
    #[test]
    fn the_title_has_its_recipes_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let table = RvaTable::leonida_embedded();
        let code = place_hook_tests::bytes_in_file::<34>(&file, table.leonida_rva(RECIPE_LOOK_UP.name));
        assert!(code.is_some_and(|code| RECIPE_LOOK_UP.matches(&code)));
    }
}
