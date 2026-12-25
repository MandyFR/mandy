// What the host's passers-by wear, counted: included into `hook.rs`. Written for Leonida.
//
// A guest is told somebody's model and one key: that of the outfit they wear, if it is one of the title's. Whoever wears one
// that was put together of single pieces has no such key, and stands in an outfit by chance at the guest's. How many of a
// street that is, and how many pieces there would be to say, is not known: this counts them, in one line of the log every
// ten seconds of a host's session. Nothing is changed by it.

/// In the part of a character with its clothes: how many outfits it has on, one over the other, and the first of them; in
/// that its key and what sort it is.
const OUTFITS_ON: u64 = 0x154;
const OUTFITS: u64 = 0x158;
const OUTFIT_KEY: u64 = 0x3E0;
const OUTFIT_SORT: u64 = 0x3E8;
/// Put together of single pieces.
const PUT_TOGETHER: u8 = 3;
/// So many are looked at, those of the host's list in its order.
const LOOKED_AT: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WearsOutfit {
    /// Of the title's, by its key.
    Known(u32),
    /// By the key and the second word of its recipe (`leonida_clothes.rs`).
    PutTogether([u32; 2]),
    /// Nothing that says so.
    None,
}

fn outfit_worn(base: u64, rvas: &RvaTable, number: u32) -> WearsOutfit {
    if rvas.fn_get_ped_metaped_comp == 0 || number == 0 {
        return WearsOutfit::None;
    }
    // SAFETY: the title's own look-up by an entity's number, which answers 0 for none, on its thread.
    let part_of: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + rvas.fn_get_ped_metaped_comp) as usize) };
    let part = part_of(number);
    let word = |at: u64| trainer::safe_read::<u64>(at as usize).filter(|to| *to > 0x10000);
    if part <= 0x10000 || trainer::safe_read::<u32>((part + OUTFITS_ON) as usize).unwrap_or(0) == 0 {
        return WearsOutfit::None;
    }
    let Some(first) = word(part + OUTFITS).and_then(word) else { return WearsOutfit::None };
    match trainer::safe_read::<u8>((first + OUTFIT_SORT) as usize).map(|sort| sort & 0xF) {
        Some(PUT_TOGETHER) => match trainer::safe_read::<[u32; 2]>((first + OUTFIT_KEY) as usize) {
            Some(goes_by) => WearsOutfit::PutTogether(goes_by),
            None => WearsOutfit::None,
        },
        Some(_) => match trainer::safe_read::<u32>((first + OUTFIT_KEY) as usize) {
            Some(key) if key != 0 => WearsOutfit::Known(key),
            _ => WearsOutfit::None,
        },
        None => WearsOutfit::None,
    }
}

/// Every ten seconds of a host's session.
fn say_what_they_wear(base: u64, rvas: &RvaTable, now_ms: u64) {
    static SAID_MS: AtomicU64 = AtomicU64::new(0);
    if now_ms.saturating_sub(SAID_MS.load(Ordering::Relaxed)) < WORLD_SAID_MS {
        return;
    }
    let people = people_of_the_street();
    if people.is_empty() {
        return;
    }
    SAID_MS.store(now_ms, Ordering::Relaxed);
    let began = Instant::now();
    let (mut known, mut together, mut none) = (0, Vec::new(), 0);
    for one in people.iter().take(LOOKED_AT).filter(|one| still_stands(base, rvas, one.0, one.1)) {
        match outfit_worn(base, rvas, one.1) {
            WearsOutfit::Known(_) => known += 1,
            WearsOutfit::PutTogether(goes_by) => together.push(goes_by),
            WearsOutfit::None => none += 1,
        }
    }
    // (What each is made of, of a few: that takes longer.)
    let looked_at = together.len().min(12);
    let recipes: Vec<Clothes> = together.iter().take(looked_at).filter_map(|goes_by| recipe_of(base, rvas, *goes_by)).collect();
    let pieces = || recipes.iter().map(|recipe| recipe.pieces.len());
    let lists = recipes.iter().map(|recipe| recipe.keys.len() + recipe.numbers.len()).sum::<usize>();
    tracing::info!(
        "online, what people around wear: {known} an outfit of the title's, {} one put together ({} of {looked_at} recipes \
         found, {} pieces and {} lists each, {} pieces at most), {none} none that says so; {} people in all; read in {} us",
        together.len(), recipes.len(), pieces().sum::<usize>() / recipes.len().max(1), lists / recipes.len().max(1),
        pieces().max().unwrap_or(0), people.len(), began.elapsed().as_micros(),
    );
}

#[cfg(test)]
mod leonida_wears_tests {
    use super::fake_title::{BASE, title};
    use super::*;

    /// The title's part of a character with its clothes: its number says which.
    extern "system" fn clothes_of(number: u32) -> u64 {
        let block = || Box::leak(Box::new([0u8; 0x400]));
        let (part, list, outfit) = (block(), block(), block());
        outfit[OUTFIT_KEY as usize..][..4].copy_from_slice(&if number == 3 { 0u32 } else { 0xCAFE }.to_le_bytes());
        outfit[OUTFIT_SORT as usize] = if number == 2 { 0x13 } else { 0x10 };
        list[..8].copy_from_slice(&(outfit.as_ptr() as u64).to_le_bytes());
        part[OUTFITS as usize..][..8].copy_from_slice(&(list.as_ptr() as u64).to_le_bytes());
        part[OUTFITS_ON as usize] = u8::from(number != 4);
        if number == 5 { 0 } else { part.as_ptr() as u64 }
    }

    #[test]
    fn an_outfit_put_together_is_told_from_one_of_the_titles() {
        let mut t = title();
        t.table.fn_get_ped_metaped_comp = clothes_of as *const () as u64 - BASE;
        let worn = [1, 2, 3, 4, 5].map(|number| outfit_worn(BASE, &t.table, number));
        use WearsOutfit::{Known, None, PutTogether};
        assert_eq!(worn, [Known(0xCAFE), PutTogether([0xCAFE, 0]), None, None, None]);
    }
}
