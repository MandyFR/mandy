//! `LEONIDA_NATIVE_SHADER_FOG_BURSTS=0` has the translations of the fog's march again. (One test: the switch is read once in a process.)
use leonida_native_pack::{Card, is_made_anew, set_card};

#[test]
fn a_switch_has_the_translations_of_the_fog_again() {
    // SAFETY: this program has one test, and nothing else has begun.
    unsafe { std::env::set_var("LEONIDA_NATIVE_SHADER_FOG_BURSTS", "0") };
    let nvidia = Card { nvidia: true, amd: false, rdna2: false, rdna3: false, intel: false, lanes: 32, mac: false, rays: true, barycentrics: true };
    set_card(nvidia);
    let ours = |hash| is_made_anew(hash, nvidia, 7).ours;
    // The fog in rain and plain haze, two of the seventeen, and thick mist's two; and the light of the lamps, which has a source of the same kind.
    let fog = [0x481d_8caa_494c_661c, 0xc7fe_ccae_4e01_e454, 0xce30_cb33_0ef3_4306, 0x919b_afe0_17d5_9512];
    assert_eq!((fog.map(ours), ours(0x48e7_4d16_cbfa_45e3)), ([false; 4], true));
}
