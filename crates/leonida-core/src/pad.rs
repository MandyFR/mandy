//! The keyboard's stand-in gamepad: which key drives each gamepad control.
//!
//! Input reads the keys through it, and anything that shows a control to
//! the player names the key from it, so both agree. It knows nothing of
//! readings or devices.

/// The Windows virtual key of Backspace.
pub const VK_BACK: u8 = 0x08;
/// The Windows virtual key of Tab.
pub const VK_TAB: u8 = 0x09;
/// The Windows virtual key of Enter.
pub const VK_RETURN: u8 = 0x0D;
/// The Windows virtual key of Esc.
pub const VK_ESCAPE: u8 = 0x1B;
/// The Windows virtual key of the left arrow.
pub const VK_LEFT: u8 = 0x25;
/// The Windows virtual key of the up arrow.
pub const VK_UP: u8 = 0x26;
/// The Windows virtual key of the right arrow.
pub const VK_RIGHT: u8 = 0x27;
/// The Windows virtual key of the down arrow.
pub const VK_DOWN: u8 = 0x28;

/// Declares the gamepad's controls and the list of all of them from one
/// list, so that the list cannot miss a control.
macro_rules! pad_controls {
    ($($control:ident),* $(,)?) => {
        /// A control of a gamepad.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum PadControl {
            $($control),*
        }

        impl PadControl {
            /// Every control, in the order declared.
            pub const ALL: &[Self] = &[$(Self::$control),*];
        }
    };
}

pad_controls!(
    Menu,
    View,
    A,
    B,
    X,
    Y,
    Up,
    Down,
    Left,
    Right,
    LeftShoulder,
    RightShoulder,
    LeftStick,
    RightStick,
    LeftTrigger,
    RightTrigger,
    LeftStickUp,
    LeftStickDown,
    LeftStickLeft,
    LeftStickRight,
    RightStickUp,
    RightStickDown,
    RightStickLeft,
    RightStickRight,
);

/// The virtual key that drives `control` on the keyboard's stand-in gamepad;
/// README lists them.
#[must_use]
pub const fn fallback_key(control: PadControl) -> u8 {
    match control {
        PadControl::Menu => VK_ESCAPE,
        PadControl::View => VK_TAB,
        PadControl::A => VK_RETURN,
        PadControl::B => VK_BACK,
        PadControl::X => b'X',
        PadControl::Y => b'Y',
        PadControl::Up => VK_UP,
        PadControl::Down => VK_DOWN,
        PadControl::Left => VK_LEFT,
        PadControl::Right => VK_RIGHT,
        PadControl::LeftShoulder => b'Q',
        PadControl::RightShoulder => b'E',
        PadControl::LeftStick => b'F',
        PadControl::RightStick => b'H',
        PadControl::LeftTrigger => b'Z',
        PadControl::RightTrigger => b'C',
        PadControl::LeftStickUp => b'W',
        PadControl::LeftStickDown => b'S',
        PadControl::LeftStickLeft => b'A',
        PadControl::LeftStickRight => b'D',
        PadControl::RightStickUp => b'I',
        PadControl::RightStickDown => b'K',
        PadControl::RightStickLeft => b'J',
        PadControl::RightStickRight => b'L',
    }
}

/// Where the letters are on the keyboard: scan code (set 1) and the letter a US layout
/// prints there. What a program binds by itself is read by its place, not by what a layout
/// prints on it, so the same keys are under the fingers on every layout (Z/Q/S/D on
/// AZERTY): the stand-in pad's letters ([`letter_in_layout`]) and those of the ready-made
/// layouts of keys ([`letters_in_layout`]).
pub const LETTER_POSITIONS: [(u32, u8); 26] = [
    (0x10, b'Q'),
    (0x11, b'W'),
    (0x12, b'E'),
    (0x13, b'R'),
    (0x14, b'T'),
    (0x15, b'Y'),
    (0x16, b'U'),
    (0x17, b'I'),
    (0x18, b'O'),
    (0x19, b'P'),
    (0x1E, b'A'),
    (0x1F, b'S'),
    (0x20, b'D'),
    (0x21, b'F'),
    (0x22, b'G'),
    (0x23, b'H'),
    (0x24, b'J'),
    (0x25, b'K'),
    (0x26, b'L'),
    (0x2C, b'Z'),
    (0x2D, b'X'),
    (0x2E, b'C'),
    (0x2F, b'V'),
    (0x30, b'B'),
    (0x31, b'N'),
    (0x32, b'M'),
];

/// The scan code of the letter `vk` on a US layout.
#[must_use]
pub fn letter_position(vk: u8) -> Option<u32> {
    LETTER_POSITIONS.iter().find(|(_, letter)| *letter == vk).map(|&(scan, _)| scan)
}

/// The letter a layout has where the US layout has `letter` ([`LETTER_POSITIONS`]);
/// `scan_to_vk` is the layout's scan code to virtual key
/// (`MapVirtualKeyExW`). Any other key, or a place where the layout has no letter: `letter`.
#[must_use]
pub fn letter_in_layout(letter: u8, scan_to_vk: impl Fn(u32) -> u32) -> u8 {
    match letter_position(letter).map(scan_to_vk) {
        Some(vk @ 0x41..=0x5A) => vk as u8,
        _ => letter,
    }
}

/// A to Z: the key (virtual key) that each letter of a US keyboard stands for on another one.
pub type Letters = [u8; 26];

/// A US keyboard's own.
pub const US_LETTERS: Letters = *b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// The keys a layout has where a US one has its letters, a sign's key as good as a letter's: on
/// AZERTY, Z for W and Q for A. `scan_to_vk` as for [`letter_in_layout`]. A place without a key
/// leaves the letter, and no two letters get one key.
///
/// M stays M where no other letter's place has that key: it stands for the map by its name, and
/// AZERTY has a comma at its place.
#[must_use]
pub fn letters_in_layout(scan_to_vk: impl Fn(u32) -> u32) -> Letters {
    let mut here = US_LETTERS.map(|letter| match letter_position(letter).map(&scan_to_vk) {
        Some(vk @ (0x41..=0x5A | 0xBA..=0xC2 | 0xDB..=0xE4)) => vk as u8,
        _ => letter,
    });
    if !here.contains(&b'M') {
        here[usize::from(b'M' - b'A')] = b'M';
    }
    beside(here, |_| true, &[])
}

/// `here` with the letters back on their own keys that would get one of `taken`, and those that would then get the key
/// of such a letter; only the letters `used` count. So no two of them share a key that had two on a US keyboard.
#[must_use]
pub fn beside(mut here: Letters, used: impl Fn(u8) -> bool, taken: &[u8]) -> Letters {
    let own = US_LETTERS;
    let counts: Vec<usize> = (0..own.len()).filter(|&i| used(own[i])).collect();
    while let Some(&back) = counts.iter().find(|&&i| {
        here[i] != own[i] && (taken.contains(&here[i]) || counts.iter().any(|&j| j != i && here[j] == here[i]))
    }) {
        here[back] = own[back];
    }
    here
}

#[cfg(test)]
mod tests {
    use super::{PadControl, US_LETTERS, beside, fallback_key, letter_in_layout, letters_in_layout};

    /// An AZERTY layout's letters at the US letters' places (A and Q, W and Z swapped;
    /// the US M place holds a comma).
    fn azerty(scan: u32) -> u32 {
        match scan {
            0x10 => u32::from(b'A'),
            0x11 => u32::from(b'Z'),
            0x1E => u32::from(b'Q'),
            0x2C => u32::from(b'W'),
            0x32 => 0xBC,
            0x12 => u32::from(b'E'),
            0x1F => u32::from(b'S'),
            0x20 => u32::from(b'D'),
            _ => 0,
        }
    }

    #[test]
    fn the_letters_read_by_place_are_named_as_the_layout_prints_them() {
        let shown = |letter| letter_in_layout(letter, azerty);
        // W/A/S/D are Z/Q/S/D on AZERTY; Q (left shoulder) is A there, Z (left trigger) W.
        assert_eq!(b"WASDQZ".map(shown), *b"ZQSDAW");
        // M is read as the layout prints it, so it keeps its name; so does a place with no letter.
        assert_eq!(shown(b'M'), b'M');
        assert_eq!(letter_in_layout(b'E', |_| 0), b'E');
        // A US layout changes nothing.
        let us = |scan| super::LETTER_POSITIONS.iter().find(|(s, _)| *s == scan).map_or(0, |&(_, l)| u32::from(l));
        assert!(super::LETTER_POSITIONS.iter().all(|&(_, l)| letter_in_layout(l, us) == l));
    }

    /// The key that each place of a letter has in six layouts, as `MapVirtualKeyExW` answers for their scan codes: the
    /// three rows from left to right, a sign's key by its number.
    const LAYOUTS: [(&str, [&[u8]; 3]); 6] = [
        ("US", [b"QWERTYUIOP", b"ASDFGHJKL", b"ZXCVBNM"]),
        ("Russian", [b"QWERTYUIOP", b"ASDFGHJKL", b"ZXCVBNM"]),
        ("AZERTY", [b"AZERTYUIOP", b"QSDFGHJKL", b"WXCVBN\xBC"]),
        ("QWERTZ", [b"QWERTZUIOP", b"ASDFGHJKL", b"YXCVBNM"]),
        ("Dvorak", [b"\xDE\xBC\xBEPYFGCRL", b"AOEUIDHTN", b"\xBAQJKXBM"]),
        ("Bepo", [b"B\xDFPO\xC0\xDDVDLJ", b"AUIE\xBCCTSR", b"\xDCYX\xBEK\xDEQ"]),
    ];

    fn on(name: &str) -> impl Fn(u32) -> u32 + use<> {
        let rows = LAYOUTS.iter().find(|(of, _)| *of == name).expect("a layout of the table").1;
        move |scan| {
            let (row, first) = [(rows[0], 0x10), (rows[1], 0x1E), (rows[2], 0x2C)]
                .into_iter()
                .rfind(|&(_, first)| scan >= first)
                .expect("the place of a letter");
            u32::from(row[(scan - first) as usize])
        }
    }

    #[test]
    fn the_keys_of_a_layout_are_where_a_us_keyboard_has_its_letters() {
        let here = |name: &str, letters: &[u8]| -> Vec<u8> {
            let all = letters_in_layout(on(name));
            letters.iter().map(|l| all[usize::from(l - b'A')]).collect()
        };
        assert_eq!(letters_in_layout(on("US")), US_LETTERS);
        assert_eq!(letters_in_layout(on("Russian")), US_LETTERS, "its letters have the keys of a US one");
        assert_eq!(here("AZERTY", b"WASDQZE"), b"ZQSDAWE");
        assert_eq!(here("QWERTZ", b"WASDYZ"), b"WASDZY");
        assert_eq!(here("Dvorak", b"WASDQE"), b"\xBCAOE\xDE\xBE", "signs are keys as good as letters");
        assert_eq!(here("Bepo", b"WASDQE"), b"\xDFAUIBP");
    }

    #[test]
    fn m_stays_m_where_no_other_letter_has_that_key() {
        for (name, _) in LAYOUTS {
            assert_eq!(letters_in_layout(on(name))[12], b'M', "{name}");
        }
        // Where another place has it, M goes to its own place like the rest.
        let taken = |scan: u32| match scan {
            0x10 => u32::from(b'M'),
            0x32 => u32::from(b'Q'),
            _ => on("US")(scan),
        };
        let all = letters_in_layout(taken);
        assert_eq!((all[16], all[12]), (b'M', b'Q'));
    }

    #[test]
    fn no_two_letters_get_one_key_on_any_layout() {
        let distinct = |mut all: Vec<u8>| {
            all.sort_unstable();
            all.dedup();
            all.len()
        };
        for (name, _) in LAYOUTS {
            assert_eq!(distinct(letters_in_layout(on(name)).to_vec()), 26, "{name}");
        }
        // A layout that answers nothing, or nonsense, leaves the letters as they are.
        assert_eq!(letters_in_layout(|_| 0), US_LETTERS);
        assert_eq!(letters_in_layout(|_| u32::from(b'A')), US_LETTERS);
        assert_eq!(letters_in_layout(|_| 0x1_0041), US_LETTERS);
        // The place of W has no key, that of A has W's: A does not take it from W.
        let odd = |scan: u32| match scan {
            0x11 => 0,
            0x1E => u32::from(b'W'),
            _ => on("US")(scan),
        };
        assert_eq!(letters_in_layout(odd), US_LETTERS);
    }

    #[test]
    fn a_letter_keeps_its_own_key_where_the_other_one_is_taken() {
        let azerty = letters_in_layout(on("AZERTY"));
        let all = |_: u8| true;
        assert_eq!(beside(azerty, all, &[]), azerty, "nothing taken");
        // Z is another line's: W cannot go there and stays W, so Z cannot go to W and stays too. A and Q go on.
        let left = beside(azerty, all, b"Z");
        assert_eq!([left[22], left[25], left[0], left[16]], *b"WZQA");
        // A letter nobody uses is in nobody's way.
        let left = beside(azerty, |letter| letter != b'W', b"Z");
        assert_eq!(left[25], b'W', "W is free: Z's place has it");
    }

    #[test]
    fn every_control_has_a_key_of_its_own() {
        let mut keys: Vec<u8> = PadControl::ALL.iter().map(|&c| fallback_key(c)).collect();
        keys.sort_unstable();
        keys.dedup();

        assert_eq!(keys.len(), 24);
    }
}
