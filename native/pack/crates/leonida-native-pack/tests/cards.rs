//! Which of our own programs each kind of card takes, asked as the pack asks it. (One test: the card is one for the whole process.)
use leonida_native_pack::{Card, is_made_anew, own_programs, set_card};

#[test]
fn an_intel_card_alone_takes_sound_rays_and_typed_counts() {
    if std::env::vars().any(|(name, _)| name.starts_with("LEONIDA_NATIVE_SHADER_")) {
        return;
    }
    let nvidia = Card { nvidia: true, amd: false, rdna2: false, rdna3: false, intel: false, lanes: 32, mac: false, rays: true, barycentrics: true };
    let other = Card { nvidia: false, ..nvidia };
    let amd = Card { nvidia: false, amd: true, lanes: 64, ..nvidia };
    let intel = Card { nvidia: false, intel: true, ..nvidia };
    let without = |card| Card { rays: false, ..card };
    let of = |card| {
        set_card(card);
        own_programs()
    };
    let others = |a: &[(u64, &[u8], bool)], b: &[(u64, &[u8], bool)]| a.iter().zip(b).filter(|(a, b)| a.0 == b.0 && a.1 != b.1).count();
    let asks = |all: &[(u64, &[u8], bool)]| all.iter().filter(|p| p.2).count();
    let (plain, no_rays) = (of(nvidia), of(without(nvidia)));
    assert!(plain.len() == 111 && of(other) == plain && of(without(other)) == no_rays);
    // The 64 that trace have sound rays alone, and 21 of those count through typed views. On a card that traces none 19 still do: two count what rays meet.
    let (its, its_without) = (of(intel), of(without(intel)));
    assert_eq!((others(&its, &plain), others(&its_without, &no_rays)), (64, 19));
    let more = |its: &[(u64, &[u8], bool)], usual: &[(u64, &[u8], bool)]| asks(its) - asks(usual);
    println!("programs that ask what a view is: {} and {} on Intel's, {} and {} on others", asks(&its), asks(&its_without), asks(&plain), asks(&no_rays));
    assert!(more(&its, &plain) > 0 && more(&its_without, &no_rays) > 0);
    // Nothing of that is what a Radeon takes.
    let radeon = [of(amd), of(without(amd))].concat();
    let intels = its.iter().zip(&plain).chain(its_without.iter().zip(&no_rays)).filter(|(is, was)| is.1 != was.1).map(|(is, _)| is);
    assert!(intels.clone().count() == 83 && intels.into_iter().all(|i| !radeon.iter().any(|p| p.0 == i.0 && p.1 == i.1)));
    // A Mac's card says it is a Radeon, but Apple's compiler reads what is made: it has the sun's shadows as every other card has them.
    const SUN: u64 = 0x191e_caed_66ee_a3b1;
    let has = |card| {
        set_card(card);
        is_made_anew(SUN, card, 7).ours
    };
    assert_eq!([other, amd, Card { lanes: 32, mac: true, ..amd }].map(has), [true, false, true]);
    // And the choice goes by the card of the moment, not by the first.
    assert!(of(nvidia) == plain);
}