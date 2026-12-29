//! The black bars around cutscenes and the idle camera.
//!
//! The title frames them 2:1. On a screen wider than that its sum gives two bars more, at the sides:
//! a fifth of a 32:9 screen each, over a scene that is drawn to the edges. Those go. The ones at the
//! top and bottom stay as they are, across the whole width, and so does the player's choice to have
//! none (`no_letterbox`, Native's `cutscene_bars`).

use crate::{Code, Put, base};

pub const PART: &str = "cutscenes have no black bars at the sides";

/// Where the title takes how far the two pairs of bars are in, to multiply their sizes by:
/// `vmovsd xmm2, [IN]`, first the pair at the top and bottom, then the one at the sides.
const TAKES: usize = 0x0191_4932;
const TAKES_CODE: Code = Code::new(8, 0xe0fd_0f23_e76f_5ca0);
const IN: usize = 0x098c_16cc;

/// Takes the first alone, from `from`: the pair at the sides is not in at all.
fn takes_one(from: usize) -> Vec<u8> {
    let mut code = vec![0x50, 0x48, 0xb8]; // push rax; mov rax, from
    code.extend((from as u64).to_le_bytes());
    code.extend([0xc5, 0xfa, 0x10, 0x10]); // vmovss xmm2, [rax]
    code.extend([0x58, 0xc3]); // pop rax; ret
    code
}

pub(crate) fn places() -> Vec<Put> {
    vec![Put::Stub(TAKES, TAKES_CODE, takes_one(base() + IN))]
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(windows)]
    fn the_bars_at_the_sides_are_not_in() {
        let far = [0.75f32, 1.0];
        let at = crate::lasting(&super::takes_one(far.as_ptr() as usize)).unwrap();
        let (mut taken, mut rax) = ([9.0f32; 4], 0x1234_5678_9abcu64);
        // SAFETY: the code just made; it changes xmm2 alone.
        unsafe {
            std::arch::asm!("call {at}", "movups [{to}], xmm2", at = in(reg) at,
                to = in(reg) taken.as_mut_ptr(), inout("rax") rax, out("xmm2") _);
        }
        assert_eq!(taken, [0.75, 0.0, 0.0, 0.0]);
        assert_eq!(rax, 0x1234_5678_9abc);
    }
}
