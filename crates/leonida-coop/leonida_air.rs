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
        if its & IS_OUT == 0 || its & IS_OVER != 0 {
            continue;
        }
        let read = (
            reader.read::<u64>((one + FLIES_OBJECT) as usize).map(|o| o & !0xF).filter(|o| *o > 0x10000),
            reader.read::<u32>((one + FLIES_BY) as usize),
            reader.read::<u32>((one + FLIES_WEAPON) as usize),
        );
        if let (Some(object), Some(by), Some(weapon)) = read {
            all.push(Flies { object, by, weapon });
        }
    }
    all
}

/// What `character` has in the air goes, and bursts nowhere: the title takes the objects away as it does any of its own.
fn take_from_the_air(base: u64, rvas: &RvaTable, character: u64) {
    if rvas.fn_destroy_entity == 0 {
        return;
    }
    let Some(word) = title_word(base, rvas, rvas.ped_pool, character) else { return };
    for flies in all_that_flies(base, rvas).iter().filter(|f| f.by == word) {
        if trainer::is_entity_live_in_pool(base, rvas, rvas.object_pool, flies.object) {
            // SAFETY: the title's own call, on an object of its that is there.
            let destroy: extern "system" fn(u64, u8) =
                unsafe { std::mem::transmute((base + rvas.fn_destroy_entity) as usize) };
            destroy(flies.object, 0);
        }
    }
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

    pub(crate) fn is_over(i: usize) {
        // SAFETY: as above.
        unsafe { (*air()).marks[i] = 0 };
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
