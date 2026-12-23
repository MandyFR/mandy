// A player who burns, as the others see them: included into `hook.rs`. Written for Leonida.
//
// Who stands in the flames is found at home (`leonida_blasts.rs`), and the character that stands for a friend is kept from
// fire here: it never caught any, and a friend who burned walked about here as if nothing was. So each says whether their
// own character burns, by the title's list of fires, and in the others' games the one that stands for them is lit by the
// title's own call, as its scripts light one, and put out when they are.
//
// What burns in the streets is the host's to say: a car of its traffic, somebody who walked into the flames. Its game says
// which of those it told the others of have a fire on them, and theirs have it on what stands for each.
//
// The title lights none that flames cannot harm: the character is open to them for the call that lights it, and no
// longer. It loses nothing by them.
//
// `LEONIDA_ONLINE_ALIGHT=0`: this player says nothing of it, and nobody burns here for it.

fn burning_is_shared() -> bool {
    static SHARED: OnceLock<bool> = OnceLock::new();
    *SHARED.get_or_init(|| std::env::var("LEONIDA_ONLINE_ALIGHT").map_or(true, |v| !matches!(v.trim(), "0" | "off")))
}

/// Who burns: a friend, or a car or a person of the host's streets by the number it goes by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Who {
    Player(u32),
    OfTheStreets(u32),
}

/// Somebody who is to burn here: who, the title's word for what stands for them, and where the title keeps that.
type Burning = (Who, u32, u64);

/// One of them, and what was lit for them here.
#[derive(Clone, Copy, Debug)]
struct Alight {
    who: Who,
    /// The title's word for what stands for them, and where it is.
    word: u32,
    at: [f32; 3],
    number: Option<u32>,
    lit_ms: u64,
    tries: u8,
}

/// A friend's character that burns, or did a moment ago. The title has it flail about, and lets it drop when the flames
/// are out: it was then dragged after its player, who walked on, head down.
#[derive(Clone, Copy, Debug)]
struct AfterFire {
    peer: u32,
    character: u64,
    until_ms: u64,
    drops_since_ms: Option<u64>,
    stood_up_ms: u64,
    stood_up: u8,
    /// What the log had of it, and when.
    is: Option<AsTheTitleHasIt>,
    said_ms: u64,
}

/// For the log: a character's body, whether it is dead for the title, its health, whether there is something to draw it with,
/// and the marks of an entity by which the title may leave it out of the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
struct AsTheTitleHasIt {
    body: Option<u32>,
    dead: bool,
    health: i32,
    drawn_with: bool,
    outfit: bool,
    marks: [u32; 24],
}

/// Looked after for this long once they do not burn any more.
const AFTER_FIRE_MS: u64 = 12_000;
/// Stood up once it dropped for this long while its player is on their feet, this often at the soonest and so many times.
const DROPPED_MS: u64 = 600;
const STANDS_AGAIN_MS: u64 = 1_500;
const STANDS_MOST: u8 = 5;

/// Only then is it said, with what else is counted for whoever looks for a fault (`leonida_census.rs`).
fn census_is_wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| switched("LEONIDA_ONLINE_CENSUS", "1"))
}

fn as_the_title_has_it(base: u64, rvas: &RvaTable, ped: u64) -> AsTheTitleHasIt {
    let read = |off: u64| trainer::safe_read::<u32>((ped + off) as usize).unwrap_or(0);
    let number = entity_number(rvas, ped);
    AsTheTitleHasIt {
        body: body_state(base, rvas, number),
        dead: is_ped_dead_safe(base, rvas, ped),
        health: read_ped_health_inner(base, rvas, ped, 0).map_or(-1, |(is, _)| is as i32),
        drawn_with: trainer::safe_read::<u64>((ped + rvas.entity_draw_handler) as usize).is_some_and(|with| with > 0x10000),
        outfit: number != 0 && read_active_ped_outfit_state(base, rvas, number) != (0, 0),
        // (From 0x30 to 0x3F and from 0xA8 to 0xF7: what is between them is where it is.)
        marks: std::array::from_fn(|i| read(if i < 4 { 0x30 + 4 * i as u64 } else { 0xA8 + 4 * (i as u64 - 4) })),
    }
}

/// Lights an entity the title keeps from flames, which it stays kept from. One of the streets' people is from now on: near
/// the player they are already (`leonida_deeds.rs`).
fn light_one_kept_from_fire(base: u64, rvas: &RvaTable, entity: u64, who: Who) -> Option<u32> {
    let has = proofs_of(base, rvas, entity_number(rvas, entity))
        .and_then(|comp| trainer::safe_read::<u32>((comp + 0x10) as usize))
        .unwrap_or(0);
    let kept = has & (FIRE | ANYTHING);
    set_proofs_of(base, rvas, entity, kept, false);
    let number = light_a_fire_on(base, rvas, [0.0; 3], entity);
    let walks = trainer::safe_read::<u8>((entity + 0x30) as usize) == Some(3);
    let of_the_streets = matches!(who, Who::OfTheStreets(_)) && walks;
    set_proofs_of(base, rvas, entity, if of_the_streets { kept | FIRE } else { kept }, true);
    number
}

/// The character or the vehicle the title has the word `word` for.
fn entity_of(base: u64, rvas: &RvaTable, word: u32) -> Option<u64> {
    let pool_rva = match word >> 17 & 0x1F {
        2 => rvas.vehicle_pool,
        3 => rvas.ped_pool,
        _ => return None,
    };
    let pool = trainer::safe_read::<u64>((base + pool_rva) as usize).filter(|p| *p > 0x10000)?;
    let first = trainer::safe_read::<u64>((pool + rvas.pool_storage) as usize)?;
    let each = u64::from(trainer::safe_read::<u32>((pool + rvas.pool_elem_size) as usize)?);
    let entity = first + u64::from(word & 0x1_FFFF) * each;
    (title_word(base, rvas, pool_rva, entity) == Some(word)).then_some(entity)
}

/// Of the streets this game told the others of, if they are this game's, what burns: by the numbers they go by.
fn streets_that_burn(base: u64, rvas: &RvaTable, on_things: &[FireHere]) -> Vec<u32> {
    if on_things.is_empty() || !crate::coop::is_world_sync_authority() {
        return Vec::new();
    }
    let burn: Vec<u64> = on_things.iter().filter_map(|f| entity_of(base, rvas, f.on?)).collect();
    let told = COOP_WS_HOST_NET_MAP.lock().unwrap_or_else(|e| e.into_inner());
    let its = |(id, (_, entity, number)): (&u32, &(bool, u64, u32))| {
        (burn.contains(entity) && entity_number(rvas, *entity) == *number).then_some(*id)
    };
    let mut all: Vec<u32> = told.iter().flatten().filter_map(its).collect();
    all.sort_unstable();
    all
}

/// What stands here for those of the host's streets that burn. `None`: they are being looked after just now.
fn street_things_alight(base: u64, rvas: &RvaTable) -> Option<Vec<Burning>> {
    let said = crate::coop::leonida_streets_alight();
    if said.is_empty() || crate::coop::is_world_sync_authority() {
        return Some(Vec::new());
    }
    let streets = COOP_WORLD_SYNC_ENTS.try_lock().ok()?;
    let its = |s: &CoopWorldSyncSlot| {
        let pool_rva = if s.is_veh { rvas.vehicle_pool } else { rvas.ped_pool };
        Some((Who::OfTheStreets(s.net_id), title_word(base, rvas, pool_rva, s.ent_ptr)?, s.ent_ptr))
    };
    Some(streets.iter().filter(|s| said.contains(&s.net_id)).filter_map(its).collect())
}

impl Flames {
    /// The friends' characters after [`Self::step_alight`]: one that dropped while its player walks stands up.
    fn step_after_fire(&mut self, base: u64, rvas: &RvaTable, now: &FlamesNow) {
        let now_ms = now.now_ms;
        for a in &self.alight {
            let Who::Player(peer) = a.who else { continue };
            let Some(o) = now.others.iter().find(|o| o.peer == peer) else { continue };
            let until_ms = now_ms + AFTER_FIRE_MS;
            match self.after_fire.iter_mut().find(|w| (w.peer, w.character) == (peer, o.character)) {
                Some(w) => w.until_ms = until_ms,
                None => self.after_fire.push(AfterFire {
                    peer,
                    character: o.character,
                    until_ms,
                    drops_since_ms: None,
                    stood_up_ms: 0,
                    stood_up: 0,
                    is: None,
                    said_ms: 0,
                }),
            }
        }
        let there = |w: &AfterFire| now.others.iter().find(|o| (o.peer, o.character) == (w.peer, w.character));
        self.after_fire.retain(|w| now_ms < w.until_ms && there(w).is_some());
        for w in &mut self.after_fire {
            let drops = body_tumbles(base, rvas, entity_number(rvas, w.character)) && !there(w).is_some_and(|o| o.lies);
            w.drops_since_ms = drops.then(|| w.drops_since_ms.unwrap_or(now_ms));
            let long = w.drops_since_ms.is_some_and(|since| now_ms - since >= DROPPED_MS);
            if long && w.stood_up < STANDS_MOST && (w.stood_up == 0 || now_ms - w.stood_up_ms >= STANDS_AGAIN_MS) {
                (w.stood_up, w.stood_up_ms) = (w.stood_up + 1, now_ms);
                apply_remote_ped_ragdoll(base, rvas, w.character, false);
                tracing::info!(
                    target: "leonida_coop::meter",
                    "online: player {} walks and their character dropped after it burned: stood up (time {})",
                    w.peer, w.stood_up
                );
            }
            if census_is_wanted() && now_ms - w.said_ms >= 500 {
                let is = as_the_title_has_it(base, rvas, w.character);
                if w.is != Some(is) {
                    (w.is, w.said_ms) = (Some(is), now_ms);
                    tracing::info!(
                        target: "leonida_coop::meter",
                        "online: player {}'s character in or after the flames: body {:?}, dead {}, health {}, drawn with something {}, an \
                         outfit {}, marks {:x?}",
                        w.peer, is.body, is.dead, is.health, is.drawn_with, is.outfit, is.marks
                    );
                }
            }
        }
    }

    /// `on_things`: the fires that burn on somebody or something; `me` and `words`: the title's words for this player's
    /// character and for those of `now.others`.
    fn step_alight(
        &mut self,
        base: u64,
        rvas: &RvaTable,
        on_things: &[FireHere],
        me: Option<u32>,
        words: &[Option<u32>],
        now: &FlamesNow,
    ) {
        let burn_on = |word: u32| on_things.iter().filter(move |f| f.on == Some(word));
        crate::coop::leonida_say_alight(me.is_some_and(|me| burn_on(me).next().is_some()));
        crate::coop::leonida_say_who_burns_there(streets_that_burn(base, rvas, on_things));

        let Some(mut burning) = street_things_alight(base, rvas) else { return };
        let said = crate::coop::leonida_others_alight();
        let friends = now.others.iter().zip(words).filter(|(o, _)| said.contains(&o.peer));
        burning.extend(friends.filter_map(|(o, word)| Some((Who::Player(o.peer), (*word)?, o.character))));
        self.alight.retain(|a| {
            let burns = burning.iter().any(|b| (b.0, b.1) == (a.who, a.word));
            if !burns {
                // (One the title lit there itself as well.)
                burn_on(a.word).filter(|f| f.number.is_none()).for_each(|f| put_out_here(base, rvas, f));
                a.number.into_iter().for_each(|n| put_out(base, rvas, n));
                tracing::info!(target: "leonida_coop::meter", "online: {:?} burns no more", a.who);
            }
            burns
        });
        for (who, word, entity) in burning {
            let i = self.alight.iter().position(|a| a.who == who).unwrap_or_else(|| {
                self.alight.push(Alight { who, word, at: [0.0; 3], number: None, lit_ms: 0, tries: 0 });
                self.alight.len() - 1
            });
            let a = &mut self.alight[i];
            if let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(entity, rvas) {
                a.at = at;
            }
            let since = now.now_ms.saturating_sub(a.lit_ms);
            if burn_on(word).next().is_some() || a.tries >= AGAIN_MOST || (a.lit_ms != 0 && since < AGAIN_AFTER_MS) {
                continue;
            }
            // What was lit before is over: the title let it go, in the water for one.
            a.number.take().into_iter().for_each(|n| put_out(base, rvas, n));
            (a.lit_ms, a.tries) = (now.now_ms, a.tries + 1);
            a.number = light_one_kept_from_fire(base, rvas, entity, who);
            tracing::info!(
                target: "leonida_coop::meter",
                "online: {who:?} burns: what stands for them here {} (time {})",
                if a.number.is_some() { "is lit" } else { "could not be lit" },
                a.tries
            );
        }
    }
}

#[cfg(test)]
mod leonida_alight_tests {
    use super::fake_fires::{asked, begins_on, burn_on, burn_out_all, fires, goes_out, refuses};
    use super::fake_title::{BASE, Kind, Title, proofs, set_place, set_proofs, title};
    use super::*;

    const FRIEND: u32 = 7;
    const HERE: [f32; 3] = [100.0, 200.0, 20.0];
    /// What the character that stands for a friend is kept from.
    const KEPT: u32 = FIRE | BLASTS | STEAM_AND_SMOKE | 1 << 3;

    struct World {
        t: Title,
        me: u64,
        friend: u64,
        /// The friend was knocked down.
        lies: std::cell::Cell<bool>,
    }

    impl World {
        fn new() -> Self {
            let mut t = title();
            fires(&mut t);
            crate::coop::leonida_forget_burns();
            let (me, friend) = (t.player(HERE), t.make(Kind::Ped, [HERE[0] + 5.0, HERE[1], HERE[2]]));
            set_proofs(friend, KEPT);
            Self { t, me, friend, lies: Default::default() }
        }

        fn word(&self, ped: u64) -> Option<u32> {
            title_word(BASE, &self.t.table, self.t.table.ped_pool, ped)
        }

        /// Updates of the game from `from` to `to`, 28 a second.
        fn plays(&self, peace: bool, from: u64, to: u64) {
            let others = [FlamesOf { peer: FRIEND, character: self.friend, may_burn_me: !peace, lies: self.lies.get() }];
            for now_ms in (from..to).step_by(36) {
                let at = super::fake_title::place(self.me);
                let now = FlamesNow { me: [self.me, 0], at, others: &others, may_burn_me: !peace, now_ms };
                step_flames(BASE, &self.t.table, &now);
            }
        }
    }

    /// Each says it of their own character alone, for as long as there is a fire on it.
    #[test]
    fn a_player_says_that_they_burn_for_as_long_as_they_do() {
        let w = World::new();
        let on_the_friend = begins_on(HERE, None, w.word(w.friend).unwrap());
        w.plays(false, 1_000, 1_200);
        assert!(!crate::coop::leonida_own_alight());
        let on_me = begins_on(HERE, w.word(w.friend), w.word(w.me).unwrap());
        w.plays(false, 1_200, 1_400);
        assert!(crate::coop::leonida_own_alight());
        assert!(crate::coop::leonida_own_fires().is_empty(), "it is no fire on the ground");
        goes_out(on_me);
        w.plays(false, 1_400, 1_600);
        assert!(!crate::coop::leonida_own_alight());
        // Nobody said that the friend burns, or that they do not: what the title did there is left alone.
        assert_eq!(burn_on(w.word(w.friend)), 1);
        goes_out(on_the_friend);
    }

    /// The friend walks into a fire: their character here burns until they do not, and is kept from harm all along.
    #[test]
    fn a_friend_who_burns_is_seen_burning_and_loses_nothing_here() {
        let w = World::new();
        w.plays(false, 1_000, 1_200);
        assert_eq!(asked(), 0);
        crate::coop::leonida_heard_alight(FRIEND, true);
        w.plays(false, 1_200, 5_000);
        assert_eq!((burn_on(w.word(w.friend)), asked()), (1, 1), "lit, and once");
        assert_eq!(proofs(w.friend), KEPT, "nothing can harm it that could not before");
        assert!(!crate::coop::leonida_own_alight(), "and it is not said back as this player's");
        // The title lets it go, in the water for one: lit again if they still burn, but not for ever.
        burn_out_all();
        w.plays(false, 5_000, 5_400);
        assert_eq!((burn_on(w.word(w.friend)), asked()), (1, 2));
        crate::coop::leonida_heard_alight(FRIEND, false);
        w.plays(false, 5_400, 5_600);
        assert_eq!((burn_on(w.word(w.friend)), proofs(w.friend)), (0, KEPT));
        w.plays(false, 5_600, 9_000);
        assert_eq!(asked(), 2);
        // The next time it is a new one; and at the end of the session nobody is left burning.
        crate::coop::leonida_heard_alight(FRIEND, true);
        w.plays(false, 9_000, 9_200);
        assert_eq!(burn_on(w.word(w.friend)), 1);
        forget_flames(BASE, &w.t.table);
        assert_eq!(burn_on(w.word(w.friend)), 0);
    }

    /// The one that stands for them is another, after they died for one: it burns if they do, and the old one no more.
    #[test]
    fn it_is_the_character_that_stands_for_them_now() {
        let mut w = World::new();
        crate::coop::leonida_heard_alight(FRIEND, true);
        w.plays(false, 1_000, 1_200);
        let before = std::mem::replace(&mut w.friend, w.t.make(Kind::Ped, HERE));
        set_proofs(w.friend, KEPT);
        w.plays(false, 1_200, 1_400);
        assert_eq!((burn_on(w.word(before)), burn_on(w.word(w.friend))), (0, 1));
    }

    /// The flames are out and the title lets the character drop, while the friend walks on: it stands up, and is not held up
    /// for ever. One whose player was knocked down lies there with them.
    #[test]
    fn who_walks_on_after_the_flames_is_not_dragged_along() {
        static STOOD_UP: AtomicUsize = AtomicUsize::new(0);
        extern "system" fn stands(ped: u64, _: u8, _: u8) {
            STOOD_UP.fetch_add(1, Ordering::SeqCst);
            super::fake_title::set_body(ped, 2);
        }
        let mut w = World::new();
        w.t.has_bodies();
        w.t.table.fn_clear_ped_tasks_both = stands as *const () as u64 - BASE;
        let (body, stood) = (super::fake_title::set_body, || STOOD_UP.load(Ordering::SeqCst));
        body(w.friend, 6);
        w.plays(false, 1_000, 3_000);
        assert_eq!(stood(), 0, "they never burned: it is not for this to say");
        body(w.friend, 2);
        crate::coop::leonida_heard_alight(FRIEND, true);
        w.plays(false, 3_000, 4_000);
        crate::coop::leonida_heard_alight(FRIEND, false);
        w.plays(false, 4_000, 6_000);
        body(w.friend, 6);
        w.plays(false, 6_000, 6_400);
        assert_eq!(stood(), 0, "a stumble is left to it");
        w.lies.set(true);
        w.plays(false, 6_400, 9_000);
        assert_eq!(stood(), 0, "so does its player");
        w.lies.set(false);
        w.plays(false, 9_000, 10_000);
        assert_eq!(stood(), 1);
        // Long after, it is as any other.
        w.plays(false, 10_000, 17_000);
        body(w.friend, 6);
        w.plays(false, 17_000, 20_000);
        assert_eq!(stood(), 1);
    }

    #[test]
    fn a_title_that_refuses_is_not_asked_for_ever() {
        let w = World::new();
        refuses(true);
        crate::coop::leonida_heard_alight(FRIEND, true);
        w.plays(false, 1_000, 60_000);
        assert_eq!((asked(), proofs(w.friend)), (usize::from(AGAIN_MOST), KEPT));
    }

    /// Where the players leave each other alone, who stands beside a friend who burns does not catch fire from them.
    #[test]
    fn who_leaves_the_other_alone_does_not_burn_with_them() {
        let w = World::new();
        crate::coop::leonida_heard_alight(FRIEND, true);
        w.plays(true, 1_000, 1_400);
        assert_eq!(proofs(w.me) & FIRE, FIRE);
        set_place(w.me, [HERE[0] - 60.0, HERE[1], HERE[2]]);
        w.plays(true, 1_400, 1_600);
        assert_eq!(proofs(w.me) & FIRE, 0);
        set_place(w.me, HERE);
        w.plays(false, 1_600, 1_800);
        assert_eq!(proofs(w.me) & FIRE, 0, "with the shooting on, as beside anybody who burns");
    }

    /// The host's game: a passer-by and a car of its traffic burn, and so does somebody nobody was told of.
    #[test]
    fn the_host_says_who_burns_in_its_streets() {
        let w = World::new();
        let t = &w.t;
        let (person, car, unknown) =
            (t.make(Kind::Ped, HERE), t.make(Kind::Vehicle, HERE), t.make(Kind::Ped, HERE));
        let number = |entity| entity_number(&t.table, entity);
        let told = [(41, (false, person, number(person))), (42, (true, car, number(car))), (43, (false, w.friend, 1))];
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = Some(told.into_iter().collect());
        begins_on(HERE, None, w.word(unknown).unwrap());
        begins_on(HERE, None, w.word(w.friend).unwrap());
        let on_the_person = begins_on(HERE, None, w.word(person).unwrap());
        begins_on(HERE, None, title_word(BASE, &t.table, t.table.vehicle_pool, car).unwrap());
        w.plays(false, 1_000, 1_200);
        assert!(crate::coop::leonida_own_streets().is_empty(), "a guest's streets are nobody's");
        crate::coop::host_lobby(0, "Streets").expect("a session");
        w.plays(false, 1_200, 1_400);
        let both = crate::coop::leonida_own_streets();
        goes_out(on_the_person);
        w.plays(false, 1_400, 1_600);
        let one = crate::coop::leonida_own_streets();
        crate::coop::leave_lobby();
        *COOP_WS_HOST_NET_MAP.lock().unwrap() = None;
        assert_eq!((both, one), (vec![41, 42], vec![42]));
    }

    /// A guest's: what stands for them there burns until theirs do not, and no fire harms the person.
    #[test]
    fn the_hosts_passers_by_and_cars_burn_at_the_guests() {
        let w = World::new();
        let t = &w.t;
        let (person, car) = (t.make(Kind::Ped, HERE), t.make(Kind::Vehicle, HERE));
        let slot = |net_id, entity, is_veh| {
            let mut slot = leonida_streets_tests::slot(net_id, HERE);
            (slot.ent_ptr, slot.is_veh) = (entity, is_veh);
            slot
        };
        *COOP_WORLD_SYNC_ENTS.lock().unwrap() = vec![slot(41, person, false), slot(42, car, true), slot(44, 0, false)];
        let on = |entity, pool| burn_on(title_word(BASE, &t.table, pool, entity));
        let both = || (on(person, t.table.ped_pool), on(car, t.table.vehicle_pool));
        crate::coop::leonida_heard_streets(FRIEND, vec![41, 42, 44, 45]);
        w.plays(false, 1_000, 3_000);
        let while_they_do = (both(), proofs(person) & FIRE, proofs(car) & FIRE);
        crate::coop::leonida_heard_streets(FRIEND, vec![42]);
        w.plays(false, 3_000, 3_200);
        let after = both();
        COOP_WORLD_SYNC_ENTS.lock().unwrap().clear();
        assert_eq!(while_they_do, ((1, 1), FIRE, 0), "a car that burns is harmed by it (`leonida_deeds.rs`)");
        assert_eq!((after, asked()), ((0, 1), 2));
    }
}
