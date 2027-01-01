// The pin that hangs on the picture where another player is: included into `hook.rs`. Written for Leonida.
//
// A friend has one mark of the title's (`step_coop_native_remote_player_blips`), in the style of the player's own point on
// the map, the only one that shows on the minimap and on the pause map alike. That style has a pin on the picture too, seen
// through everything, and a friend who stands beside you needs none.
//
// The title keeps in each mark the places it shows in, a bit each: `0x1558fc0` takes them from the mark's style, and its
// list of the marks (`0x6c6350`) puts each into the lists of its places, which are made again at every update. The minimap
// goes through the first list, the pause map through the second, the one that puts the marks on the picture (`0xa1aee0`,
// through the camera's matrix) through the third, the compass through the fourth. So the third bit is the pin, and without
// it the mark is on both maps as before.

/// Where a mark says in which places it shows, and which of them is the picture.
const MARK_PLACES: u64 = 0xa9;
const ON_THE_PICTURE: u8 = 1 << 2;
/// Where a mark has its own number.
const MARK_NUMBER: u64 = 0x140;

/// "When far": the pin is there from this many metres on, and goes again nearer than that.
const PIN_FROM_M: f32 = 75.0;
const PIN_GONE_M: f32 = 60.0;

/// When a friend has a pin on the picture (F1 > Online).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FriendPin {
    #[default]
    Never,
    Far,
    Always,
}

impl FriendPin {
    pub const ALL: [FriendPin; 3] = [FriendPin::Never, FriendPin::Far, FriendPin::Always];
}

static FRIEND_PIN: AtomicU8 = AtomicU8::new(0);

pub fn set_friend_pin(to: FriendPin) {
    FRIEND_PIN.store(to as u8, Ordering::Relaxed);
}

pub fn friend_pin() -> FriendPin {
    FriendPin::ALL.get(usize::from(FRIEND_PIN.load(Ordering::Relaxed))).copied().unwrap_or_default()
}

static FRIENDS_MARKED: AtomicBool = AtomicBool::new(true);

/// Whether the other players have a mark on the minimap, the pause map and the compass (F1 > Online).
pub fn set_friends_marked(on: bool) {
    FRIENDS_MARKED.store(on, Ordering::Relaxed);
}

pub fn friends_marked() -> bool {
    FRIENDS_MARKED.load(Ordering::Relaxed)
}

/// Whether a friend this far has their pin; `had`: they have it now.
fn pin_wanted(when: FriendPin, had: bool, away_m: f32) -> bool {
    match when {
        FriendPin::Never => false,
        FriendPin::Far => away_m >= if had { PIN_GONE_M } else { PIN_FROM_M },
        FriendPin::Always => true,
    }
}

/// Takes the pin of the mark `number` at `mark`, or gives it back; `taken`: it was taken from it. Only what was taken is
/// given back: a style without a pin gets none. A mark that is another's by now is left alone.
fn put_pin(mark: u64, number: i32, wanted: bool, taken: &mut bool) {
    if mark <= 0x10000 || trainer::safe_read::<i32>((mark + MARK_NUMBER) as usize) != Some(number) {
        return;
    }
    let at = (mark + MARK_PLACES) as usize;
    let Some(places) = trainer::safe_read::<u8>(at) else { return };
    let shows = places & ON_THE_PICTURE != 0;
    if wanted == shows || (wanted && !*taken) {
        return;
    }
    if trainer::safe_write::<u8>(at, places ^ ON_THE_PICTURE) {
        *taken = !wanted;
    }
}

/// The pins of the other players' own marks, at each update: the title gives a mark its places a moment after it was made,
/// and again when its style changes. Marks that are not in the list, such as the point the player put on the map, are not
/// looked at.
fn step_friend_pins(base: u64, rvas: &RvaTable, here: [f32; 3]) {
    if base <= 0x10000 || rvas.fn_blip_resolve_ptr == 0 {
        return;
    }
    let Ok(mut marks) = COOP_REMOTE_PLAYER_NATIVE_BLIPS.try_lock() else { return };
    let when = friend_pin();
    for mark in marks.iter_mut().filter(|m| m.local_handle != 0) {
        let away = (0..3).map(|i| (mark.last_pos[i] - here[i]).powi(2)).sum::<f32>().sqrt();
        let resolve: extern "system" fn(i32) -> u64 =
            unsafe { std::mem::transmute((base + rvas.fn_blip_resolve_ptr) as usize) };
        put_pin(
            resolve(mark.local_handle),
            mark.local_handle,
            pin_wanted(when, !mark.pin_taken, away),
            &mut mark.pin_taken,
        );
    }
}

#[cfg(test)]
mod leonida_pins_tests {
    use super::*;

    /// A mark of the title's as far as this goes: its number and its places.
    fn mark(number: i32, places: u8) -> Vec<u8> {
        let mut bytes = vec![0u8; 0x160];
        bytes[MARK_NUMBER as usize..][..4].copy_from_slice(&number.to_le_bytes());
        bytes[MARK_PLACES as usize] = places;
        bytes
    }

    #[test]
    fn a_pin_is_never_there_unless_asked_for() {
        assert_eq!(FriendPin::default(), FriendPin::Never);
        for away in [0.0, 50.0, 5_000.0] {
            for had in [true, false] {
                assert!(!pin_wanted(FriendPin::Never, had, away));
                assert!(pin_wanted(FriendPin::Always, had, away));
            }
        }
    }

    /// Walking up and down at the limit does not make it blink.
    #[test]
    fn far_has_a_margin() {
        let mut had = false;
        let mut changes = 0;
        for away in [80.0, 70.0, 74.0, 66.0, 61.0, 74.0, 59.0, 61.0, 74.0, 60.0, 74.9, 76.0] {
            let now = pin_wanted(FriendPin::Far, had, away);
            changes += usize::from(now != had);
            had = now;
        }
        assert_eq!((had, changes), (true, 3), "there, gone under 60 m, there from 75 m");
        assert!(!pin_wanted(FriendPin::Far, false, f32::NAN));
    }

    /// Both maps and the compass keep the mark, whatever becomes of the pin.
    #[test]
    fn only_the_picture_loses_the_mark() {
        let mut m = mark(0x1234, 0x1f);
        let (at, mut taken) = (m.as_mut_ptr() as u64, false);
        put_pin(at, 0x1234, false, &mut taken);
        assert_eq!((m[MARK_PLACES as usize], taken), (0x1b, true));
        // The title gave the style's places again.
        m[MARK_PLACES as usize] = 0x1f;
        put_pin(m.as_mut_ptr() as u64, 0x1234, false, &mut taken);
        assert_eq!((m[MARK_PLACES as usize], taken), (0x1b, true));
        put_pin(m.as_mut_ptr() as u64, 0x1234, true, &mut taken);
        assert_eq!((m[MARK_PLACES as usize], taken), (0x1f, false));
        let others: Vec<u8> = mark(0x1234, 0x1f);
        assert_eq!(m, others, "nothing else was written");
    }

    /// Another's mark in the same place, such as the player's own point, keeps its pin; and a style that has none gets none.
    #[test]
    fn no_other_mark_is_touched() {
        let mut m = mark(0x5678, 0x1f);
        let mut taken = false;
        put_pin(m.as_mut_ptr() as u64, 0x1234, false, &mut taken);
        assert_eq!((m[MARK_PLACES as usize], taken), (0x1f, false));
        put_pin(0, 0x1234, false, &mut taken);
        let mut none = mark(0x1234, 0x03);
        put_pin(none.as_mut_ptr() as u64, 0x1234, true, &mut taken);
        assert_eq!((none[MARK_PLACES as usize], taken), (0x03, false));
    }
}
