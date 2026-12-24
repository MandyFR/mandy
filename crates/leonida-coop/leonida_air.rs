// What the title has in the air: included into `hook.rs`. Written for Leonida.
//
// A bottle, a grenade, a charge, a rocket: each is an object of the title's world with a part of its own, in a list apart.
// No script handle is asked for any of them: the title has only so many.

/// In one of the list: the object, its marks, who threw it, and the weapon it is of.
const FLIES_OBJECT: u64 = 0x08;
const FLIES_MARKS: u64 = 0x20;
const FLIES_BY: u64 = 0x2C;
const FLIES_WEAPON: u64 = 0x16C;
const IS_OUT: u32 = 1;
const IS_OVER: u32 = 1 << 5;
const FLYING_MOST: u32 = 1_024;

/// A thing in the title's list.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Flies {
    object: u64,
    by: u32,
    weapon: u32,
}

/// All that are out of a hand. Read, and nothing else.
fn all_that_flies(base: u64, rvas: &RvaTable) -> Vec<Flies> {
    all_that_is_thrown(base, rvas).into_iter().filter_map(|(f, marks)| (marks & (IS_OUT | IS_OVER) == IS_OUT).then_some(f)).collect()
}

/// All in the title's list, with their marks: in a hand, in the air, or over.
fn all_that_is_thrown(base: u64, rvas: &RvaTable) -> Vec<(Flies, u32)> {
    let list = rvas.leonida_rva("thrown_pool");
    let mut reader = trainer::FastSafeReader::new();
    let pool = if list == 0 { None } else { reader.read::<u64>((base + list) as usize) };
    let Some(pool) = pool.filter(|p| *p > 0x10000) else { return Vec::new() };
    let (Some(first), Some(each), Some(places), Some(marks), Some(taken)) = (
        reader.read::<u64>(pool as usize).filter(|p| *p > 0x10000),
        reader.read::<u32>((pool + 0x08) as usize).filter(|n| (0x200..0x1000).contains(n)),
        reader.read::<u32>((pool + 0x0C) as usize).filter(|n| (1..=FLYING_MOST).contains(n)),
        reader.read::<u64>((pool + 0x28) as usize).filter(|p| *p > 0x10000),
        reader.read::<u32>((pool + 0x30) as usize).filter(|mask| *mask != 0),
    ) else {
        return Vec::new();
    };
    let mut all = Vec::new();
    for i in 0..u64::from(places) {
        if reader.read::<u32>((marks + i * 4) as usize).is_none_or(|m| m & taken != taken) {
            continue;
        }
        let one = first + i * u64::from(each);
        let its = reader.read::<u32>((one + FLIES_MARKS) as usize).unwrap_or(0);
        let read = (
            reader.read::<u64>((one + FLIES_OBJECT) as usize).map(|o| o & !0xF).filter(|o| *o > 0x10000),
            reader.read::<u32>((one + FLIES_BY) as usize),
            reader.read::<u32>((one + FLIES_WEAPON) as usize),
        );
        if let (Some(object), Some(by), Some(weapon)) = read {
            all.push((Flies { object, by, weapon }, its));
        }
    }
    all
}

/// The objects the title was asked to take away and still has: the object and its number.
static ASKED_OUT: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());

/// Has a thing go, now or as soon as the title is done making it (`leonida_whole.rs`).
fn take_object_away(base: u64, rvas: &RvaTable, object: u64) {
    if !trainer::is_entity_live_in_pool(base, rvas, rvas.object_pool, object) {
        return;
    }
    if is_at_rest(base, rvas, object) {
        take_away(base, rvas, object);
    } else {
        is_taken_later(object, entity_number(rvas, object));
    }
}

/// Takes a thing out of the air: it bursts nowhere. The title takes the object away as it does any of its own, some
/// updates later, and has no mark on an object that it was asked, as it has on a vehicle: asked again while it is still
/// there, it would take it away twice. So it is asked once.
fn take_away(base: u64, rvas: &RvaTable, object: u64) {
    let there = |object| trainer::is_entity_live_in_pool(base, rvas, rvas.object_pool, object);
    let one = (object, entity_number(rvas, object));
    let mut asked = ASKED_OUT.lock().unwrap_or_else(|e| e.into_inner());
    asked.retain(|a| there(a.0) && entity_number(rvas, a.0) == a.1);
    // (One that is still being made is asked for at the next look.)
    if rvas.fn_destroy_entity == 0 || one.1 == 0 || !there(object) || asked.contains(&one) || !is_at_rest(base, rvas, object) {
        return;
    }
    keep_what_was_asked(rvas, "a thing asked away", object);
    asked.push(one);
    drop(asked);
    // SAFETY: the title's own call, on an object of its that is there and that it was not asked for.
    let destroy: extern "system" fn(u64, u8) =
        unsafe { std::mem::transmute((base + rvas.fn_destroy_entity) as usize) };
    destroy(object, 0);
}

/// What `character` has in the air goes.
fn take_from_the_air(base: u64, rvas: &RvaTable, character: u64) {
    let Some(word) = title_word(base, rvas, rvas.ped_pool, character) else { return };
    let all = all_that_flies(base, rvas);
    all.iter().filter(|f| f.by == word).for_each(|f| take_away(base, rvas, f.object));
}

/// What the character of a friend fires or throws by itself is seen leaving its hands, for this long and this far.
const SEEN_FOR_MS: u64 = 400;
const SEEN_FOR_M: f32 = 15.0;
/// It goes at once this near to this player.
const TOO_NEAR_M: f32 = 12.0;

/// Those of theirs in the air: the object and its number, and where and when it was first seen.
static THEIRS_IN_THE_AIR: Mutex<Vec<(u64, u32, [f32; 3], u64)>> = Mutex::new(Vec::new());

/// Once an update: what the characters that stand for the others have in the air goes before it can hit something. Their
/// player may have missed: this player's car, or the host's streets, are not to pay for what nobody fired there.
fn step_the_air(base: u64, rvas: &RvaTable, me: [f32; 3], now_ms: u64) {
    if !blasts_are_found_at_home() {
        return;
    }
    let word = |(c, peer): (&AtomicU64, &AtomicU32)| {
        Some((title_word(base, rvas, rvas.ped_pool, c.load(Ordering::Acquire))?, peer.load(Ordering::Acquire)))
    };
    let theirs: Vec<(u32, u32)> = STAND_FOR_THE_OTHERS.iter().zip(&STAND_FOR).filter_map(word).collect();
    let mut seen = THEIRS_IN_THE_AIR.lock().unwrap_or_else(|e| e.into_inner());
    if theirs.is_empty() {
        seen.clear();
        return;
    }
    let mut now = Vec::new();
    for f in all_that_flies(base, rvas) {
        let Some((_, peer)) = theirs.iter().find(|t| t.0 == f.by) else { continue };
        let number = entity_number(rvas, f.object);
        let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(f.object, rvas) else { continue };
        let known = seen.iter().find(|s| (s.0, s.1) == (f.object, number)).copied();
        let one @ (_, _, from, since) = known.unwrap_or((f.object, number, at, now_ms));
        // (Not beside the picture of the one their player threw; and never one that would burst into flames or smoke.)
        let over = now_ms.saturating_sub(since) >= SEEN_FOR_MS
            || length(minus(at, from)) >= SEEN_FOR_M
            || is_pictured(*peer)
            || leaves_fire_or_smoke(base, rvas, f.weapon);
        if over || length(minus(at, me)) <= TOO_NEAR_M {
            take_away(base, rvas, f.object);
        } else {
            now.push(one);
        }
    }
    *seen = now;
}

#[cfg(test)]
pub(crate) mod fake_air {
    use super::fake_title::{BASE, Title};
    use super::*;

    const PLACES: usize = 16;
    const EACH: usize = 0x310;

    #[repr(C, align(16))]
    struct Air {
        head: [u64; 8],
        marks: [u32; PLACES],
        things: [[u8; EACH]; PLACES],
        pool: u64,
    }

    fn air() -> *mut Air {
        static AT: OnceLock<usize> = OnceLock::new();
        // SAFETY: plain numbers, for which all zero is a value; never freed.
        *AT.get_or_init(|| Box::into_raw(unsafe { Box::<Air>::new_zeroed().assume_init() }) as usize) as *mut Air
    }

    /// The list, empty, in the table of `title`.
    pub(crate) fn sky(title: &mut Title) {
        // SAFETY: a block that is never freed; one test at a time (`fake_title::title`).
        unsafe {
            std::ptr::write_bytes(air(), 0, 1);
            let head = [&raw const (*air()).things as u64, EACH as u64 | (PLACES as u64) << 32, 0, 0, 0];
            (&mut (*air()).head)[..5].copy_from_slice(&head);
            (*air()).head[5] = &raw const (*air()).marks as u64;
            (*air()).head[6] = 1 << 16;
            (*air()).pool = &raw const (*air()).head as u64;
            ASKED_OUT.lock().unwrap_or_else(|e| e.into_inner()).clear();
            THEIRS_IN_THE_AIR.lock().unwrap_or_else(|e| e.into_inner()).clear();
            title.table.leonida_set_rva("thrown_pool", &raw const (*air()).pool as u64 - BASE);
        }
    }

    /// `object` leaves the hand of who the title calls `by`.
    pub(crate) fn throws(object: u64, by: u32, weapon: u32) -> usize {
        // SAFETY: as above.
        unsafe {
            let i = (0..PLACES).find(|i| (*air()).marks[*i] == 0).expect("room in the air");
            (*air()).marks[i] = 1 << 16 | 3;
            let one = &raw mut (*air()).things[i] as u64;
            // (The lowest bits of the object's address are the title's marks.)
            assert!(trainer::safe_write::<u64>((one + FLIES_OBJECT) as usize, object | 1));
            assert!(trainer::safe_write::<u32>((one + FLIES_MARKS) as usize, IS_OUT));
            assert!(trainer::safe_write::<u32>((one + FLIES_BY) as usize, by));
            assert!(trainer::safe_write::<u32>((one + FLIES_WEAPON) as usize, weapon));
            i
        }
    }

    /// The same while it is still in the hand, drawn back.
    pub(crate) fn draws_back(object: u64, by: u32, weapon: u32) -> usize {
        let i = throws(object, by, weapon);
        // SAFETY: as above.
        let one = unsafe { &raw mut (*air()).things[i] as u64 };
        assert!(trainer::safe_write::<u32>((one + FLIES_MARKS) as usize, 0));
        i
    }

    pub(crate) fn is_over(i: usize) {
        // SAFETY: as above.
        unsafe { (*air()).marks[i] = 0 };
    }

    /// Their character fires, and their player may have missed: it is seen leaving, and hits nobody's car.
    #[test]
    fn what_a_friends_character_fires_goes_before_it_hits_something() {
        use super::fake_title::{Kind, set_place, title};
        let mut t = title();
        sky(&mut t);
        let (me, friend, passer_by) =
            (t.player([0.0; 3]), t.make(Kind::Ped, [60.0, 0.0, 0.0]), t.make(Kind::Ped, [70.0, 0.0, 0.0]));
        let word = |ped| title_word(BASE, &t.table, t.table.ped_pool, ped).unwrap();
        let fires = |by: u64, x: f32| {
            let object = t.make(Kind::Object, [x, 0.0, 1.0]);
            throws(object, word(by), 7);
            object
        };
        let step = |now_ms| {
            step_the_air(BASE, &t.table, [0.0; 3], now_ms);
            t.deleted()
        };
        note_who_stands_for_the_others([(7, friend)].into_iter());
        let others = [fires(me, 3.0), fires(passer_by, 5.0)];
        // A charge that lies there, a rocket, one that is fired beside this player.
        let [charge, rocket, near] = [58.0, 57.0, 9.0].map(|x| fires(friend, x));
        assert_eq!(step(1_000), [near]);
        set_place(rocket, [48.0, 0.0, 1.0]);
        assert!(step(1_100).is_empty(), "it is seen to leave");
        set_place(rocket, [41.0, 0.0, 1.0]);
        assert_eq!(step(1_200), [rocket]);
        assert!(step(1_399).is_empty());
        assert_eq!(step(1_400), [charge]);
        assert!(others.iter().all(|o| t.live(*o)), "this player's and a passer-by's are the title's business");
        // The one their player threw is shown here: none beside it.
        *PICTURED.lock().unwrap() = vec![3, 7];
        let second = fires(friend, 58.0);
        assert_eq!(step(1_900), [second]);
        PICTURED.lock().unwrap().clear();
        // The title takes its time: what is still there, and comes nearer, is not asked for again, by whichever way.
        t.keeps_all(true);
        let slow = fires(friend, 9.0);
        assert_eq!(step(2_000), [slow]);
        assert!(step(2_036).is_empty() && step(3_000).is_empty());
        take_from_the_air(BASE, &t.table, friend);
        assert!(t.deleted().is_empty(), "nor when theirs bursts");
        // Another one at its address is another one.
        super::fake_title::renumber(slow);
        assert_eq!(step(3_036), [slow]);
        t.keeps_all(false);
        note_who_stands_for_the_others(std::iter::empty());
        fires(friend, 58.0);
        assert!(step(9_000).is_empty() && THEIRS_IN_THE_AIR.lock().unwrap().is_empty(), "they left");
    }

    #[test]
    fn a_friends_character_has_nothing_left_in_the_air_once_theirs_has_burst() {
        use super::fake_title::{Kind, title};
        let mut t = title();
        sky(&mut t);
        let (me, friend) = (t.player([0.0; 3]), t.make(Kind::Ped, [10.0, 0.0, 0.0]));
        let word = |ped| title_word(BASE, &t.table, t.table.ped_pool, ped).unwrap();
        let [mine, theirs, held] = [2.0, 8.0, 9.0].map(|x| t.make(Kind::Object, [x, 0.0, 1.0]));
        throws(mine, word(me), 7);
        throws(theirs, word(friend), 7);
        let one = all_that_flies(BASE, &t.table);
        assert_eq!(one, [Flies { object: mine, by: word(me), weapon: 7 }, Flies { object: theirs, by: word(friend), weapon: 7 }]);
        note_a_told_blast(BASE, &t.table, friend, [9.0, 0.0, 0.0]);
        assert_eq!(t.deleted(), [theirs]);
        assert!(t.live(mine) && t.live(held));
        // Nothing is asked of a title whose list is not known.
        t.table.leonida_set_rva("thrown_pool", 0);
        assert!(all_that_flies(BASE, &t.table).is_empty());
        TOLD_BLASTS.lock().unwrap().clear();
    }
}
