//! How many processors this process may use.

use std::num::NonZeroUsize;

/// The logical processors this process may run on, none where the system does not say. The standard library counts the
/// whole PC on Windows: held to some of them, by the player or a tool, the game would start threads for processors it
/// cannot use.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
pub fn processors() -> Option<NonZeroUsize> {
    std::thread::available_parallelism().ok().map(|all| held_to(all, own()))
}

/// `all`, or as many as `own` has: 0 is no answer (a process in several groups of processors gets it).
fn held_to(all: NonZeroUsize, own: usize) -> NonZeroUsize {
    NonZeroUsize::new(own.count_ones() as usize).map_or(all, |n| n.min(all))
}

/// The processors this process is held to, a bit each; 0 where it has all of its group.
#[cfg(windows)]
fn own() -> usize {
    #[link(name = "kernel32", kind = "raw-dylib")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn GetProcessAffinityMask(process: *mut std::ffi::c_void, own: *mut usize, system: *mut usize) -> i32;
    }
    let (mut own, mut system) = (0usize, 0usize);
    // SAFETY: the process's own handle, which needs no closing, and two values of ours.
    let failed = unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut own, &mut system) } == 0;
    if failed || own == system { 0 } else { own }
}

/// (Elsewhere the standard library's count goes by it already.)
#[cfg(not(windows))]
fn own() -> usize {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_held_to_some_processors_has_those() {
        let n = |n| NonZeroUsize::new(n).unwrap();
        assert_eq!([held_to(n(24), 0), held_to(n(24), 0xFFF), held_to(n(4), 0xFFF)], [n(24), n(12), n(4)]);
        assert!(processors().is_some());
    }
}
