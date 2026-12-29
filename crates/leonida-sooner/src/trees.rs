//! The groups of trees far away change into nearer ones over twice the way.
//!
//! Where flat trees take the place of a whole group's far model, the title fades one into the
//! other over the length of its setting `imposter.trees.SLODFadeLength`, 25 metres unless its files
//! say otherwise. It asks for that once, at its start. In a car at speed that is less than a
//! second, and a whole wood changes at once. Twice the length begins nearer and ends where the
//! title's ends: nothing is drawn farther away than before. (Origin: native/NOTICE.md.)

/// The title's getter of a setting by its name's hash, with what stands where nobody set it.
const SETTING: usize = 0x501_ACA0;

/// In place of the title's call that asks for the length.
pub(crate) extern "win64" fn fade_length(name: u32, otherwise: f32) -> f32 {
    // SAFETY: the title's own function, with what it was called with. The title runs by now.
    let setting = unsafe {
        std::mem::transmute::<usize, extern "win64" fn(u32, f32) -> f32>(crate::title() + SETTING)
    };
    longer(setting(name, otherwise))
}

fn longer(metres: f32) -> f32 {
    2.0 * metres
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_far_fade_is_twice_as_long_and_none_stays_none() {
        assert_eq!([0.0, 25.0].map(super::longer), [0.0, 50.0]);
    }
}
