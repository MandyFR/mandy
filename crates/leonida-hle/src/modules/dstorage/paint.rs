//! Two props of the title's that are seen through from afar wherever their paint is chipped: a fridge and a cooker.
//!
//! The fourth channel of a material's texture says where the paint goes, or how solid the material is: a switch among the material's constants
//! picks which. It is on for these two up close. Their coarser level has the same materials, with the same textures and constants, but the switch
//! left off, and the fridge's own lamp lights the front of its door through the chips. The switch is taken over from the level up close as the
//! props are read. (Origin: `native/NOTICE.md`.)

/// The size of a material's constants, and the switch in them: a float, 1 or 0.
const CONSTANTS: usize = 0x1f0;
const SWITCH: std::ops::Range<usize> = 0x100..0x104;
const ON: [u8; 4] = 1f32.to_le_bytes();

struct Prop {
    /// Its size, packed and unpacked: no other read is taken for it, for its materials have to be the ones known here as well.
    packed: usize,
    bytes: usize,
    /// The constants of a material up close, and of the same one from afar.
    materials: &'static [(usize, usize)],
}

const PROPS: [Prop; 2] = [
    // prop_am_cooker_01b
    Prop { packed: 0x28dc, bytes: 0x9e40, materials: &[(0x2408, 0x2b88)] },
    // prop_am_fridge_04a
    Prop { packed: 0x4184, bytes: 0xff60, materials: &[(0x68c8, 0x7048), (0x6dc8, 0x72c8)] },
];

/// Corrects `out`, what `packed` bytes of a file unpacked to, if it is one of the props. Two materials that differ in more than the switch are
/// not the ones known here, and stay as they are.
pub(super) fn correct(packed: usize, out: &mut [u8]) {
    let Some(prop) = PROPS.iter().find(|p| p.packed == packed && p.bytes == out.len()) else { return };
    for &(near, far) in prop.materials {
        let Some(near) = out.get(near..near + CONSTANTS).and_then(|m| <[u8; CONSTANTS]>::try_from(m).ok()) else { return };
        let Some(far) = out.get_mut(far..far + CONSTANTS) else { return };
        if near[SWITCH] == ON && near[..SWITCH.start] == far[..SWITCH.start] && near[SWITCH.end..] == far[SWITCH.end..] {
            far[SWITCH].copy_from_slice(&ON);
        }
    }
}

#[cfg(test)]
mod paint_tests {
    use super::*;

    /// A stand-in for a prop: numbers everywhere, both levels of a material alike but for the switch.
    fn made(prop: &Prop) -> Vec<u8> {
        let mut out: Vec<u8> = (0..prop.bytes).map(|n| (n * 7 % 251) as u8).collect();
        for &(near, far) in prop.materials {
            out[near + SWITCH.start..near + SWITCH.end].copy_from_slice(&ON);
            out.copy_within(near..near + CONSTANTS, far);
            out[far + SWITCH.start..far + SWITCH.end].fill(0);
        }
        out
    }

    #[test]
    fn the_coarse_level_has_the_switch_of_the_fine_one() {
        for prop in &PROPS {
            let (was, mut out) = (made(prop), made(prop));
            correct(prop.packed, &mut out);
            let mut wanted = was.clone();
            prop.materials.iter().for_each(|&(_, far)| wanted[far + SWITCH.start..far + SWITCH.end].copy_from_slice(&ON));
            assert!(out == wanted, "the switch, and nothing else");
            // A second time there is nothing to do.
            correct(prop.packed, &mut out);
            assert!(out == wanted);
        }
    }

    #[test]
    fn what_is_not_the_prop_stays() {
        let prop = &PROPS[1];
        let was = made(prop);
        let same = |packed: usize, mut out: Vec<u8>| {
            let before = out.clone();
            correct(packed, &mut out);
            assert!(out == before);
        };
        same(prop.packed + 1, was.clone());
        same(prop.packed, was[..was.len() - 1].to_vec());
        // Materials that differ elsewhere too, or whose switch is off up close.
        let mut other = was.clone();
        prop.materials.iter().for_each(|&(_, far)| other[far] ^= 1);
        same(prop.packed, other);
        let mut off = was;
        prop.materials.iter().for_each(|&(near, _)| off[near + SWITCH.start..near + SWITCH.end].fill(0));
        same(prop.packed, off);
    }
}
