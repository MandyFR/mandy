//! Without ray tracing the engine's scene for the rays rests.
//!
//! In every frame one of the engine's tasks (`+0x16ef290`) goes through the whole scene for what rays would hit. With ray tracing off nothing is built of
//! it and no ray finds anything ([`crate::render`]), so nobody reads it. The engine has a short way through that task for its menus, which keeps what is
//! there and prepares nothing, and that is the way it goes then. Whether it builds on a queue of its own (`+0x1f91a00`) is answered with no for the same
//! reason. Ray tracing only comes back with the next start, so nothing is ever read of a scene that rested.
//!
//! From a GPL-3.0-or-later port (NOTICE.md), where 6 to 7 ms of a processor's work a frame and half a millisecond of the frame were measured with six
//! cores; not measured here. `LEONIDA_NATIVE_RAY_SCENE_REST=0`: the scene is prepared in every frame.
use super::image;

/// The task gets `cl`, whether it is to prepare everything (`mov ecx, ebx`): never (`xor ecx, ecx`).
const IN_FULL: (usize, [u8; 2], [u8; 2]) = (0x93_CD9A, [0x89, 0xD9], [0x31, 0xC9]);
/// The question for the queue, a call whose answer is in `al`: no (`xor eax, eax` and a nop of three bytes).
const OWN_QUEUE: (usize, [u8; 5], [u8; 5]) = (0x325_EDD8, [0xE8, 0x23, 0x2C, 0xD3, 0xFE], [0x31, 0xC0, 0x0F, 0x1F, 0x00]);
/// What shows that the two are what they are: the call of the task, its short way, and where the answer goes.
const KNOWN: [(usize, &[u8]); 3] = [
    (0x93_CD9C, &[0xE8, 0xEF, 0x24, 0xDB, 0x00]),
    (0x16E_F2FD, &[0x84, 0xC9, 0x0F, 0x84, 0xCF, 0x28, 0x00, 0x00]),
    (0x325_EDE1, &[0x88, 0x05, 0xCB, 0xEA, 0x1A, 0x05]),
];

fn rests(rays: bool, wanted: bool) -> bool {
    !rays && wanted
}

/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(super) unsafe fn install(hash: &str, base: usize) {
    if hash == image::BUILD && rests(crate::render::finds_with_rays(), super::enabled("LEONIDA_NATIVE_RAY_SCENE_REST")) {
        // SAFETY: by contract.
        match unsafe { put(base) } {
            Ok(()) => tracing::info!("the engine: its scene for the rays rests, for ray tracing is off (LEONIDA_NATIVE_RAY_SCENE_REST)"),
            Err(why) => tracing::warn!("the engine: its scene for the rays is prepared in every frame, read or not: {why}"),
        }
    }
}

/// # Safety
/// As [`install`].
unsafe fn put(base: usize) -> Result<(), String> {
    let known = KNOWN.into_iter().chain([(IN_FULL.0, &IN_FULL.1[..]), (OWN_QUEUE.0, &OWN_QUEUE.1[..])]);
    for (at, bytes) in known {
        if !image::matches(base, at, bytes) {
            return Err(format!("the program is another at +{at:#x}"));
        }
    }
    // SAFETY: by contract; whole instructions in the place of as many bytes of others.
    unsafe {
        leonida_native_loader::patch(base + IN_FULL.0, &IN_FULL.1, &IN_FULL.2).map_err(|e| e.to_string())?;
        leonida_native_loader::patch(base + OWN_QUEUE.0, &OWN_QUEUE.1, &OWN_QUEUE.2).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_rests_only_without_rays() {
        assert_eq!([(true, true), (true, false), (false, false), (false, true)].map(|(rays, wanted)| rests(rays, wanted)), [false, false, false, true]);
    }

    /// The calls and jumps lead where the comments say.
    #[test]
    fn the_places_belong_together() {
        let to = |(at, bytes): (usize, &[u8]), opcode: usize| {
            let next = at + opcode + 4;
            next.wrapping_add_signed(i32::from_le_bytes(bytes[opcode..opcode + 4].try_into().unwrap()) as isize)
        };
        assert_eq!(to(KNOWN[0], 1), 0x16E_F290);
        assert_eq!(IN_FULL.0 + IN_FULL.1.len(), KNOWN[0].0, "the argument is put there right before the call");
        assert_eq!(to(KNOWN[1], 4), 0x16F_1BD4);
        assert_eq!(to((OWN_QUEUE.0, &OWN_QUEUE.1), 1), 0x1F9_1A00);
        assert_eq!(to(KNOWN[2], 2), 0x840_D8B2);
        assert_eq!((IN_FULL.1.len(), OWN_QUEUE.1.len()), (IN_FULL.2.len(), OWN_QUEUE.2.len()));
    }
}
