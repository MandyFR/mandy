//! Over all of the game's own programs, which are not here: `LEONIDA_NATIVE_TEST_GAME` names the game's folder.
use std::collections::BTreeSet;

use leonida_native_pack::{Card, Made, make, of_game, set_card};
use leonida_native_shader::emit::{asks_for_barycentrics, set_host_sparing_barycentrics};

/// Those that ask for a weight, and may show in the picture what is left of one: nobody has compared it with zero in its place (`by_hash/no_weights.rs`).
const OPEN: [u64; 3] = [0x1a61_01f0_2414_8411, 0x1e94_7a3e_61b4_69b7, 0x84da_f764_998e_c15e];

/// An Arc of the A series has a program for every one of the game's but those three, and none of them asks for barycentrics. Red where another version of the game, or
/// of the converter, brings one that asks and that nobody has shown to do without.
///
/// `LEONIDA_NATIVE_TEST_PACK=<file>`: the pack stays there. It is what `make-pack --card intel-32-without-barycentrics` makes from nothing, to hold another against.
#[test]
#[ignore = "wants the game's folder (LEONIDA_NATIVE_TEST_GAME), and takes some minutes"]
fn every_program_that_asks_for_barycentrics_is_known() {
    let game = std::env::var("LEONIDA_NATIVE_TEST_GAME").expect("the game's folder");
    let threads = std::env::var("LEONIDA_NATIVE_TEST_THREADS").ok().and_then(|n| n.parse().ok()).unwrap_or(4);
    let card = Card { nvidia: false, amd: false, rdna2: false, rdna3: false, intel: true, lanes: 32, mac: false, rays: true, barycentrics: false };
    set_card(card);
    set_host_sparing_barycentrics(true);
    let all = of_game(game.as_ref(), threads).expect("the game's programs");
    let at = std::env::temp_dir().join(format!("leonida-native-whole-game-{}", std::process::id()));
    let work = at.join("work");
    std::fs::create_dir_all(&work).unwrap();
    // (What it refuses is missing, with these words.)
    let asks = |made: &Made| if asks_for_barycentrics(&made.code) { Err("it asks for barycentrics".to_owned()) } else { Ok(()) };
    let pack = std::env::var_os("LEONIDA_NATIVE_TEST_PACK").map_or_else(|| at.join("whole.pack"), Into::into);
    let went = make(&all, card, None, &work, &pack, threads, &asks, &|_, _| ());
    let _ = std::fs::remove_dir_all(&at);
    let went = went.expect("a pack");
    let missing: BTreeSet<String> = went.missing.iter().map(|m| format!("{:016x}: {}", m.hash, m.why)).collect();
    println!("{} programs, made {:?}, missing {}", all.len(), went.made, missing.len());
    let of_weights: BTreeSet<u64> = went.missing.iter().filter(|m| m.why.contains("barycentrics")).map(|m| m.hash).collect();
    assert_eq!(of_weights, OPEN.into_iter().collect(), "not made for want of barycentrics: {missing:#?}");
}
