//! What the `no_vignette` option did to each final program the title draws, said once at its first draw.
//!
//! The option takes the permanent vignette out of the translation (`leonida_shader::emit::vignette`), and a
//! hand-written program that has it gives way to that translation (`crate::shader_replace`). A line at the start can
//! only say what is to be done; until this one, it said so while a hand-written program drew the vignette all the same.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use super::Shader;

/// How a final program that has the vignette's block is drawn with the option on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drawn {
    /// Its translation, without the block.
    Without,
    /// Hand-written code in its place, which the option does not change.
    Replaced,
}

/// How a pixel program is drawn, if it is one the option is about (`changes`: its translation is another with the
/// option on); `replaced`: whether hand-written code runs in its place.
fn drawn(changes: bool, replaced: bool) -> Option<Drawn> {
    match (changes, replaced) {
        (false, _) => None,
        (true, false) => Some(Drawn::Without),
        (true, true) => Some(Drawn::Replaced),
    }
}

/// Whether `container` may be one of the title's final programs, by its size and name: asked before its code is read,
/// for this is asked of every pixel program drawn (`the_permanent_vignette_is_in_the_final_programs_of_the_game`, of
/// `apps/leonida` `shader.rs`, holds it to the game's own).
fn may_be_final(container: &[u8]) -> bool {
    container.len() <= 16_384 && container.windows(9).any(|w| w == b"Composite")
}

/// The programs said already.
static SAID: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// The first draw with a pipeline of these shaders: with the option on, says of a final program whether it is drawn
/// without its vignette. Nothing with the option off.
pub(super) fn first_draw(shaders: &[Arc<Shader>]) {
    use leonida_shader::emit::vignette;
    if !vignette::left_out() {
        return;
    }
    for shader in shaders.iter().filter(|s| s.stage == "pixel" && may_be_final(&s.container)) {
        let Some(translated) = shader.translated() else { continue };
        let Some(how) = drawn(vignette::changes(&shader.container), translated.replaced) else { continue };
        let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
        if !said.get_or_insert_with(HashSet::new).insert(shader.hash.clone()) {
            continue;
        }
        drop(said);
        match how {
            Drawn::Without => {
                tracing::info!(hash = %shader.hash, "no_vignette: final program drawn without the permanent vignette");
            }
            Drawn::Replaced => tracing::warn!(
                hash = %shader.hash,
                "no_vignette: final program drawn WITH the permanent vignette: the hand-written program in its place \
                 (LEONIDA_SHADER_REPLACE) has it, and the option changes the translation alone"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replacement_that_keeps_the_vignette_is_not_said_to_be_without_it() {
        assert_eq!(drawn(true, false), Some(Drawn::Without));
        assert_eq!(drawn(true, true), Some(Drawn::Replaced));
        // A program without the block is not spoken of, whatever runs in its place.
        assert_eq!(drawn(false, false), None);
        assert_eq!(drawn(false, true), None);
    }

    #[test]
    fn only_a_small_program_of_the_composites_name_is_looked_into() {
        assert!(may_be_final(b"..PS_CompositeX.."));
        assert!(!may_be_final(b"..PS_Terrain.."));
        let mut large = b"PS_CompositeX".to_vec();
        large.resize(16_385, 0);
        assert!(!may_be_final(&large));
    }
}
