//! `LEONIDA_NATIVE_SHADER_FOG_BURSTS=0` has the translations of the fog's march again. (One test: the switch is read once in a process.)
use leonida_native_pack::{Card, is_made_anew, set_card};

#[test]
fn a_switch_has_the_translations_of_the_fog_again() {
    // SAFETY: this program has one test, and nothing else has begun.
    unsafe { std::env::set_var("LEONIDA_NATIVE_SHADER_FOG_BURSTS", "0") };
    let nvidia = Card { nvidia: true, amd: false, rdna2: false, rdna3: false, intel: false, lanes: 32, rays: true, barycentrics: true };
    set_card(nvidia);
    let ours = |hash| is_made_anew(hash, nvidia, 7).ours;
    // The fog in rain and plain haze, two of the fifteen; and the light of the lamps, which has a source of the same kind.
    assert_eq!([0x481d_8caa_494c_661c, 0xc7fe_ccae_4e01_e454, 0x48e7_4d16_cbfa_45e3].map(ours), [false, false, true]);
}
