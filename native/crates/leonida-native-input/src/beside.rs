//! A menu beside the game (the trainer): it goes on while the menu is open, and only the keys and buttons the menu reads are kept from it. The menu reads the
//! keys itself; of the pads it is told, as nobody else reads them.
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::keys::Keys;
use crate::pad::{A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PadState, RIGHT, RIGHT_SHOULDER, RIGHT_STICK, UP, VIEW, X, Y};

/// What the menu asks and is told. All of it once a frame, on the thread that makes it: nothing may wait.
pub struct Beside {
    /// Whether it is there at all: its combination of buttons is the game's otherwise.
    pub on: fn() -> bool,
    /// The game is not to see this key now.
    pub keeps_key: fn(u8) -> bool,
    /// ... nor these buttons, by XInput's bits.
    pub keeps_buttons: fn() -> u16,
    /// What all pads together press, by XInput's bits.
    pub pads: fn(u16),
    /// The left stick and the triggers as the game has them (right, up, left, right), and whether one of the game's menus is open.
    pub axes: fn([f32; 4], bool),
    /// Its combination was held: it opens or closes.
    pub turn: fn(),
}

static BESIDE: OnceLock<Beside> = OnceLock::new();

/// Keys somebody holds down for the game besides the player (a mod).
static HOLDS: OnceLock<fn() -> Vec<u8>> = OnceLock::new();

/// `keys` is asked once a frame which keys the game is to see down as well.
pub fn also_holds(keys: fn() -> Vec<u8>) {
    let _ = HOLDS.set(keys);
}

pub(crate) fn held_for_it() -> Keys {
    HOLDS.get().map(|keys| keys().into_iter().collect()).unwrap_or_default()
}

/// There is such a menu.
pub fn has_beside(menu: Beside) {
    let _ = BESIDE.set(menu);
}

/// Our buttons and XInput's.
const BUTTONS: [(u32, u16); 14] = [
    (UP, 0x1),
    (DOWN, 0x2),
    (LEFT, 0x4),
    (RIGHT, 0x8),
    (MENU, 0x10),
    (VIEW, 0x20),
    (LEFT_STICK, 0x40),
    (RIGHT_STICK, 0x80),
    (LEFT_SHOULDER, 0x100),
    (RIGHT_SHOULDER, 0x200),
    (A, 0x1000),
    (B, 0x2000),
    (X, 0x4000),
    (Y, 0x8000),
];

fn xinputs(buttons: u32) -> u16 {
    BUTTONS.iter().filter(|(ours, _)| buttons & ours != 0).fold(0, |all, (_, theirs)| all | theirs)
}

fn ours(buttons: u16) -> u32 {
    BUTTONS.iter().filter(|(_, theirs)| buttons & theirs != 0).fold(0, |all, (ours, _)| all | ours)
}

/// The combination: LB and RB held, then Menu held for this long.
const HOLD: Duration = Duration::from_millis(400);
/// Menu let go sooner was the game's: it gets the press late, for this long.
const LATE: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Default)]
enum Chord {
    #[default]
    Idle,
    /// Menu is kept from the game since then.
    Waits(Instant),
    /// It counted: Menu stays kept until it is let go.
    Done,
    /// The game has a press of Menu until then.
    Late(Instant),
}

const BOTH: u32 = LEFT_SHOULDER | RIGHT_SHOULDER;

impl Chord {
    /// One reading of the pads, whose Menu button becomes what the game may see. `before`: the buttons of the one before. True: the combination counts.
    fn step(&mut self, buttons: &mut u32, before: u32, now: Instant) -> bool {
        let (menu, both) = (*buttons & MENU != 0, *buttons & BOTH == BOTH);
        let mut counts = false;
        *self = match *self {
            Chord::Idle if menu && before & MENU == 0 && both => Chord::Waits(now),
            Chord::Waits(_) if !menu => Chord::Late(now + LATE),
            // (A shoulder let go first: it is the game's press.)
            Chord::Waits(_) if !both => Chord::Idle,
            Chord::Waits(since) if now.duration_since(since) >= HOLD => {
                counts = true;
                Chord::Done
            }
            Chord::Done if !menu => Chord::Idle,
            Chord::Late(until) if now >= until => Chord::Idle,
            same => same,
        };
        match *self {
            Chord::Waits(_) | Chord::Done => *buttons &= !MENU,
            Chord::Late(_) => *buttons |= MENU,
            Chord::Idle => {}
        }
        counts
    }
}

/// What is kept from one frame to the next.
#[derive(Default)]
pub(crate) struct Turn {
    chord: Chord,
    before: u32,
    /// The buttons the menu had which are still held: a new press for the game they are not.
    kept: u32,
}

impl Turn {
    /// The pads of a frame, `out` being whether the game gets nothing of them anyway.
    pub(crate) fn pads(&mut self, out: bool, pad: &mut PadState, now: Instant) {
        let Some(menu) = BESIDE.get() else { return };
        let real = pad.buttons;
        (menu.pads)(xinputs(real));
        if out || !(menu.on)() {
            self.chord = Chord::Idle;
        } else if self.chord.step(&mut pad.buttons, self.before, now) {
            (menu.turn)();
        }
        self.before = real;
        self.kept = ours((menu.keeps_buttons)()) | self.kept & real;
        pad.buttons &= !self.kept;
    }
}

/// Whether the menu has this key now.
pub(crate) fn has(vk: u8) -> bool {
    BESIDE.get().is_some_and(|menu| (menu.keeps_key)(vk))
}

/// The keys of a frame without those the menu has.
pub(crate) fn keys(down: Keys) -> Keys {
    match BESIDE.get() {
        Some(menu) if !down.is_empty() => down.iter().filter(|&vk| !(menu.keeps_key)(vk)).collect(),
        _ => down,
    }
}

/// What the game has of the sticks and triggers now.
pub(crate) fn axes(pad: &PadState, menus: impl FnOnce() -> bool) {
    if let Some(menu) = BESIDE.get() {
        (menu.axes)([pad.left_x, pad.left_y, pad.left_trigger, pad.right_trigger], menus());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_combination_counts_once_it_is_held_and_a_short_press_is_the_games() {
        let begin = Instant::now();
        let all = |at: &[(u64, u32)]| {
            let (mut chord, mut before) = (Chord::default(), 0);
            let step = |&(ms, buttons): &(u64, u32)| {
                let mut seen = buttons;
                let counts = chord.step(&mut seen, before, begin + Duration::from_millis(ms));
                before = buttons;
                (seen, counts)
            };
            at.iter().map(step).collect::<Vec<_>>()
        };
        let held = all(&[(0, BOTH), (10, BOTH | MENU), (300, BOTH | MENU), (420, BOTH | MENU), (900, BOTH | MENU), (910, BOTH), (920, 0)]);
        assert_eq!(held, [(BOTH, false), (BOTH, false), (BOTH, false), (BOTH, true), (BOTH, false), (BOTH, false), (0, false)]);
        let short = all(&[(0, BOTH), (10, BOTH | MENU), (100, BOTH), (200, BOTH), (260, BOTH)]);
        assert_eq!(short.iter().map(|s| s.0).collect::<Vec<_>>(), [BOTH, BOTH, BOTH | MENU, BOTH | MENU, BOTH]);
        assert_eq!(all(&[(0, MENU), (500, MENU | BOTH)]), [(MENU, false), (MENU | BOTH, false)], "Menu first is the game's");
    }

    /// A player's phone came out with each tap of the trainer's arrow: held it was kept from the game, a tap was remembered for it.
    #[test]
    fn a_tap_of_a_key_the_menu_has_is_not_remembered_for_the_game() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        use windows_sys::Win32::UI::WindowsAndMessaging::WM_KEYDOWN;

        if !crate::alone(concat!(module_path!(), "::a_tap_of_a_key_the_menu_has_is_not_remembered_for_the_game"), &[]) {
            return;
        }
        static OPEN: AtomicBool = AtomicBool::new(true);
        const ARROW_UP: u8 = 0x26;
        has_beside(Beside { on: || true, keeps_key: |vk| vk == ARROW_UP && OPEN.load(Relaxed), keeps_buttons: || 0, pads: |_| {}, axes: |_, _| {}, turn: || {} });
        let taps = |vk: u8| {
            crate::keys::forget_all();
            crate::keys::window_message(WM_KEYDOWN, vk.into(), 1 | 1 << 24);
            crate::keys::pressed().has(vk)
        };
        assert!(!taps(ARROW_UP) && taps(b'W'));
        OPEN.store(false, Relaxed);
        assert!(taps(ARROW_UP), "the menu is closed: it is the game's again");
    }

    #[test]
    fn buttons_are_xinputs() {
        assert_eq!((xinputs(A | MENU | UP), ours(0x1011)), (0x1011, A | MENU | UP));
        assert!(BUTTONS.iter().all(|&(button, bit)| ours(xinputs(button)) == button && xinputs(button) == bit));
    }
}
