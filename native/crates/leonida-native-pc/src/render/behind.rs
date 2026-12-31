//! What the card has behind the noughts that stand for what nobody bound (`nothing` in [`super::recorder`]).
//!
//! They are given by an address alone, which has no end for the card. Of the pack's programs those with a root view of the title's own read behind it at
//! any place, up to just below 2 GiB: where the title names nothing for that view, they get these noughts, and may read behind them. What lies there is
//! other memory of ours, or nobody's, over which a card is lost. All others read raw bytes there in the first 2048 bytes. (Counted in the pack of
//! 2.2.6: 9727 of 37773 programs have such a root view. In three recorded frames in town 15029 of them were bound, and none named nothing.)
//!
//! So the log says where they lie and what is behind them, once the world is up, and the recorder counts how often such a root view named nothing.

/// All that 32 bits reach.
const REACH: u64 = 4 << 30;

/// Where something of ours begins, how long it is, and what it is.
pub(super) type Stretch = (u64, u64, &'static str);

/// `at`, `bytes`: the noughts. `all`: what is known, in any order; some of it may lie in other of it.
pub(super) fn says(at: u64, bytes: u64, mut all: Vec<Stretch>) -> String {
    let what = format!("what nobody bound gets {} MiB at {at:#x}", bytes >> 20);
    let (mut to, end) = (at + bytes, at + REACH);
    if to >= end {
        return format!("{what}, all that a program reaches");
    }
    all.sort_unstable();
    let (mut kinds, mut nobodys): (Vec<(&str, u64)>, u64) = (Vec::new(), 0);
    for (from, long, kind) in all {
        // (Only what lies behind the noughts and is not in what came before.)
        let (from, until) = (from.max(to), (from + long).min(end));
        if until <= from {
            continue;
        }
        nobodys += from - to;
        to = until;
        match kinds.iter_mut().find(|k| k.0 == kind) {
            Some(k) => k.1 += until - from,
            None => kinds.push((kind, until - from)),
        }
    }
    nobodys += end - to;
    kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
    let kinds: String = kinds.iter().map(|(kind, bytes)| format!("{kind} {} MiB, ", bytes.div_ceil(1 << 20))).collect();
    let lie = if kinds.is_empty() { String::new() } else { format!("lie {kinds}and ") };
    format!("{what}; in the 4 GiB from there on {lie}{} MiB are nobody's by our books, which know no texture's place", nobodys >> 20)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    #[test]
    fn what_lies_behind_is_told_by_kind_and_what_is_nobodys() {
        let at = 0x1000 * MIB;
        let none = "what nobody bound gets 1 MiB at 0x100000000; in the 4 GiB from there on 4095 MiB are nobody's by our books, which know no texture's place";
        assert_eq!(says(at, MIB, Vec::new()), none);
        let all = vec![
            // Behind all that is reached; in front of it and into it; in it.
            (at + REACH, 5 * MIB, "far"),
            (at - 4 * MIB, 7 * MIB, "a"),
            (at + 2 * MIB, MIB, "a"),
            // The end of it is not reached; and one of the same kind as another.
            (at + REACH - 10 * MIB, 20 * MIB, "b"),
            (at + 100 * MIB, 200 * MIB, "b"),
            // One in the other.
            (at + 150 * MIB, 10 * MIB, "c"),
            (at + 290 * MIB, 20 * MIB, "c"),
        ];
        assert_eq!(
            says(at, MIB, all),
            "what nobody bound gets 1 MiB at 0x100000000; in the 4 GiB from there on lie b 210 MiB, c 10 MiB, a 2 MiB, and 3873 MiB are nobody's by our books, which know no texture's place"
        );
    }

    #[test]
    fn where_all_of_it_has_addresses_nothing_lies_behind() {
        assert_eq!(says(0xffff_0000_0000, REACH, vec![(0, u64::MAX, "all")]), "what nobody bound gets 4096 MiB at 0xffff00000000, all that a program reaches");
    }
}
