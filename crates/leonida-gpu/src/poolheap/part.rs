//! Which members of the pool may share a heap tile where they overlap in part
//! on the title's pages (`LEONIDA_ALIAS_PART`, `1` by default).
//!
//! In tiles, two members that share a page and do not cover it alike are kept
//! apart (`super::kept_apart`): on the console a write of one leaves the bytes
//! of the other outside the overlap as they were, on the host it scrambles the
//! whole tile. Most such pairs are a member whose last page is not full beside
//! one that covers that page: 1,529 pairs and 251 MiB of heap at 1440p on an 8
//! GB card.
//!
//! **What decides whether a pair must be apart** is whether the title may still
//! read one after it has written the other. Where the two have a byte of the
//! title's memory in common it cannot: the write of one is over that byte of the
//! other, so the title takes each into use anew, discarded, after the other's.
//! What the other had outside the overlap is given up with it, and the host may
//! scramble it. Where they share a page and no byte, both may be in use at once,
//! and a tile in common would have each write over the other. So a pair is kept
//! apart where it has no byte in common ([`Level::Textures`]).
//!
//! A texture the title reads before it writes finds what the member before it
//! left: that is so of any two that share a tile, whole or in part, and the few
//! kinds the title reads so have memory of their own with this rule
//! (`super::Own::READ`), which is what the rules by format were for: at
//! [`Level::All`] those are left out too.
//!
//! That the title gives a texture up before it takes one that overlaps it was
//! looked at in game by `super::watch` (`LEONIDA_ALIAS_WATCH=1`): over a million
//! textures taken into use, in a house, the city, a drive, by day and by night,
//! and 2.8 million times one that overlapped it in part had been given up by then,
//! none still in use. A buffer has no layout, but the title says as much of it by its
//! barriers, out of no access and into it: 278,513 times and 278,499 in eight minutes
//! at night, in fog, rain and thunder, and no pair with a buffer used at once either.
//! They stay apart but at [`Level::Buffers`] until pictures were looked at with it.
//! (888 pairs with a buffer overlap whole, and share their tiles in every layout.)
//!
//! The first layout's line says how many pairs of each kind there are and what the
//! pool would take at each level, whatever the level is.

use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER};

use super::{Formed, Own, Rule, Span, common_bytes, in_part, kept_apart_by};

/// How far members that overlap in part share memory.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Level {
    /// Not at all.
    Off,
    /// Textures with a byte in common; the rules by format hold.
    Textures,
    /// As [`Self::Textures`], with no rule by format but the kinds read before
    /// they are written.
    All,
    /// As [`Self::Textures`], and the pairs with a buffer.
    Buffers,
}

impl Level {
    pub(super) fn current() -> Self {
        static LEVEL: std::sync::OnceLock<Level> = std::sync::OnceLock::new();
        *LEVEL.get_or_init(|| {
            let level = Self::of(std::env::var("LEONIDA_ALIAS_PART").ok().as_deref());
            tracing::info!(?level, "alias pool: members that overlap in part share memory (LEONIDA_ALIAS_PART)");
            level
        })
    }

    fn of(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("2") => Self::All,
            Some("3") => Self::Buffers,
            Some(off) if ["0", "off", "false", "no", "none"].iter().any(|o| off.eq_ignore_ascii_case(o)) => Self::Off,
            _ => Self::Textures,
        }
    }

    /// Whether a pair that overlaps in part as `why` says stays apart.
    fn apart(self, why: Pair) -> bool {
        match self {
            Self::Off => true,
            Self::Textures | Self::All => why != Pair::Textures,
            Self::Buffers => why == Pair::Beside,
        }
    }
}

/// Why a pair that overlaps in part is one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Pair {
    /// On a page both have, without a byte in common anywhere: both may be in use.
    Beside,
    /// One is a buffer.
    Buffer,
    /// Two textures with bytes in common.
    Textures,
}

/// What `a` and `b` are to each other (description, bytes on each page); `None`
/// where they overlap whole on every page they share, or share none.
pub(super) fn pair((a, on_a): (&D3D12_RESOURCE_DESC, &[Span]), (b, on_b): (&D3D12_RESOURCE_DESC, &[Span])) -> Option<Pair> {
    if !in_part(on_a, on_b) {
        return None;
    }
    let buffer = |d: &D3D12_RESOURCE_DESC| d.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER;
    Some(if common_bytes(on_a, on_b) == 0 {
        Pair::Beside
    } else if buffer(a) || buffer(b) {
        Pair::Buffer
    } else {
        Pair::Textures
    })
}

/// Every pair of `members` that shares a page (`shares`) and overlaps in part.
pub(super) fn pairs(members: &[Formed], shares: &[Vec<bool>]) -> Vec<(usize, usize, Pair)> {
    let mut all = Vec::new();
    for i in 0..members.len() {
        for j in i + 1..members.len() {
            let of = |k: usize| (&members[k].desc, members[k].spans);
            if shares[i][j]
                && let Some(why) = pair(of(i), of(j))
            {
                all.push((i, j, why));
            }
        }
    }
    all
}

/// For `super::watch`: every pair of `members` that shares a page and has bytes in
/// common, and whether it overlaps in part.
pub(super) fn over_each_other(members: &[Formed], shares: &[Vec<bool>]) -> Vec<(usize, usize, bool)> {
    let mut all = Vec::new();
    for i in 0..members.len() {
        for j in (i + 1..members.len()).filter(|&j| shares[i][j]) {
            let (a, b) = (members[i].spans, members[j].spans);
            if common_bytes(a, b) != 0 {
                all.push((i, j, in_part(a, b)));
            }
        }
    }
    all
}

/// Of `pairs`, those that `level` keeps apart share nothing in `shares` from
/// here: how many.
pub(super) fn keep_apart(pairs: &[(usize, usize, Pair)], level: Level, shares: &mut [Vec<bool>]) -> usize {
    let mut apart = 0;
    for &(i, j, _) in pairs.iter().filter(|p| level.apart(p.2)) {
        (shares[i][j], shares[j][i]) = (false, false);
        apart += 1;
    }
    apart
}

/// The pairs of each kind, and the heap the pool takes where the pairs go by
/// `level` and the rest by what `level` leaves of the rules by format, for the
/// first layout's line. `as_title`: who shares a page; `heap`: the heap's bytes
/// for given shares.
pub(super) fn text(
    members: &[Formed],
    pairs: &[(usize, usize, Pair)],
    as_title: &[Vec<bool>],
    heap: impl Fn(&[Vec<bool>]) -> u64,
) -> String {
    let count = |of: Pair| pairs.iter().filter(|p| p.2 == of).count();
    let at = |level: Level| {
        let mut shares = as_title.to_vec();
        keep_apart(pairs, level, &mut shares);
        if level != Level::All {
            kept_apart_by(members, Rule::Shore, true, &mut shares);
            kept_apart_by(members, Rule::Hdr, true, &mut shares);
        }
        kept_apart_by(members, Rule::Own(if level == Level::Off { &[Own::HALF] } else { &[Own::READ] }), true, &mut shares);
        heap(&shares) >> 20
    };
    format!(
        "; of the pairs overlapping in part {} have no byte in common, {} have a buffer and {} are textures; the heap \
         where those textures share (LEONIDA_ALIAS_PART): {} MiB not, {} MiB at 1, {} MiB at 2, {} MiB with the buffers at 3",
        count(Pair::Beside),
        count(Pair::Buffer),
        count(Pair::Textures),
        at(Level::Off),
        at(Level::Textures),
        at(Level::All),
        at(Level::Buffers),
    )
}

#[cfg(test)]
mod tests {
    use super::super::tiles::{self, Laid, Member};
    use super::*;
    use windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_DIMENSION_TEXTURE2D;

    const P: usize = 64 << 10;

    fn texture() -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, ..Default::default() }
    }

    fn buffer() -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, ..Default::default() }
    }

    /// `[from, to)` of a pool of pages, by page.
    fn spans(from: usize, to: usize) -> Vec<Span> {
        (from / P..to.div_ceil(P)).map(|n| ([7, n], from.max(n * P) - n * P, to.min((n + 1) * P) - n * P)).collect()
    }

    #[test]
    fn a_pair_is_told_by_the_bytes_it_has_in_common() {
        let of = |a: (usize, usize), b: (usize, usize)| {
            pair((&texture(), &spans(a.0, a.1)), (&texture(), &spans(b.0, b.1)))
        };
        // A last page not full, under one that covers it.
        assert_eq!(of((0, 2 * P + 100), (2 * P, 4 * P)), Some(Pair::Textures));
        // The rest of that page is another's.
        assert_eq!(of((0, 2 * P + 100), (2 * P + 256, 4 * P)), Some(Pair::Beside));
        // Alike on every page, and no page in common.
        assert_eq!(of((0, 2 * P), (P, 3 * P)), None);
        assert_eq!(of((0, P), (P, 3 * P)), None);
        // Beside each other on one page, over each other on the next: the title
        // uses one after the other all the same.
        let (a, b) = (vec![([7, 1], 0, 100), ([7, 2], 0, P)], vec![([7, 1], 200, P), ([7, 2], 0, P)]);
        assert_eq!(pair((&texture(), &a), (&texture(), &b)), Some(Pair::Textures));
        assert_eq!(pair((&texture(), &a), (&buffer(), &b)), Some(Pair::Buffer));
        let levels = ["1", " 2 ", "3", "0", " Off", "on", ""].map(|v| Level::of(Some(v)));
        use Level::{All, Buffers, Off, Textures};
        assert_eq!((Level::of(None), levels), (Textures, [Textures, All, Buffers, Off, Off, Textures, Textures]));
    }

    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n.max(1) as u64) as usize
        }
    }

    /// A member of the model: its bytes of the title's memory, and its host copy.
    struct One {
        from: usize,
        to: usize,
        read_first: bool,
    }

    /// The pool as the title packs it: members of a few pages, their ends off the
    /// pages' as often as not, a few side by side on one page.
    fn pool(rnd: &mut Rng) -> Vec<One> {
        let pages = 6 + rnd.below(20);
        (0..4 + rnd.below(24))
            .map(|_| {
                let from = rnd.below(pages) * P + if rnd.below(3) == 0 { P / 4 * rnd.below(4) } else { 0 };
                let bytes = if rnd.below(4) == 0 { P / 4 } else { P * (1 + rnd.below(6)) - P / 4 * rnd.below(4) };
                One { from, to: from + bytes, read_first: false }
            })
            .collect()
    }

    fn laid(ones: &[One], apart: impl Fn(Option<Pair>) -> bool) -> (Vec<Vec<bool>>, Vec<Member>, Laid) {
        let on: Vec<Vec<Span>> = ones.iter().map(|o| spans(o.from, o.to)).collect();
        let share = |i: usize, j: usize| {
            i != j
                && on[i].iter().any(|s| on[j].iter().any(|t| t.0 == s.0))
                && !apart(pair((&texture(), &on[i]), (&texture(), &on[j])))
        };
        let shares: Vec<Vec<bool>> = (0..ones.len()).map(|i| (0..ones.len()).map(|j| share(i, j)).collect()).collect();
        let members: Vec<Member> = on
            .iter()
            .map(|s| Member { tiles: s.len() as u32 + 1, align: 1, whole: false, pages: s.iter().map(|s| Some(s.0)).collect() })
            .collect();
        let laid = tiles::lay_out(&members, &shares);
        assert!(tiles::sound(&members, &shares, &laid));
        (shares, members, laid)
    }

    /// Plays frames of the title's over `ones` laid out as `laid`, and counts the
    /// reads that found another member's bytes. The title takes a member into use
    /// where no byte of it is in use, giving up nothing it still reads; writes it
    /// whole, unless it reads it first; reads it until it lets it go.
    fn wrong_reads(rnd: &mut Rng, ones: &[One], laid: &Laid) -> u32 {
        let mut holds: Vec<Option<usize>> = vec![None; laid.top as usize];
        let mut in_use: Vec<usize> = Vec::new();
        let mut wrong = 0;
        for _ in 0..400 {
            let i = rnd.below(ones.len());
            let map = laid.maps[i].as_ref().expect("tiles");
            let mut read = |i: usize, holds: &[Option<usize>]| {
                wrong += u32::from(laid.maps[i].as_ref().unwrap().iter().any(|&t| holds[t as usize] != Some(i)));
            };
            if let Some(at) = in_use.iter().position(|&j| j == i) {
                read(i, &holds);
                if rnd.below(3) == 0 {
                    in_use.swap_remove(at);
                }
            } else if in_use.iter().all(|&j| ones[i].to <= ones[j].from || ones[j].to <= ones[i].from) {
                if ones[i].read_first {
                    read(i, &holds);
                }
                map.iter().for_each(|&t| holds[t as usize] = Some(i));
                in_use.push(i);
            }
        }
        wrong
    }

    /// The rule: a member in use never loses a byte to one that shares its tiles,
    /// over pools and frames of every kind; and the pool is smaller.
    #[test]
    fn with_pairs_of_no_common_byte_apart_no_read_finds_anothers_bytes() {
        let mut rnd = Rng(0x2545_f491_4f6c_dd1d);
        let (mut before, mut after, mut whole) = (0u64, 0u64, 0u64);
        for _ in 0..300 {
            let ones = pool(&mut rnd);
            let (_, _, rule) = laid(&ones, |p| p == Some(Pair::Beside));
            assert_eq!(wrong_reads(&mut rnd, &ones, &rule), 0);
            let (_, _, all_apart) = laid(&ones, |p| p.is_some());
            assert_eq!(wrong_reads(&mut rnd, &ones, &all_apart), 0);
            after += u64::from(rule.top);
            before += u64::from(all_apart.top);
            whole += ones.iter().map(|o| spans(o.from, o.to).len() as u64 + 1).sum::<u64>();
        }
        println!("tiles: {whole} with a copy each, {before} with every pair in part apart, {after} with the rule");
        assert!(after * 10 < before * 9, "{after} {before}");
    }

    /// Without the rule the model shows what it is for.
    #[test]
    fn pairs_of_no_common_byte_on_one_tile_write_over_each_other() {
        let mut rnd = Rng(0x2545_f491_4f6c_dd1d);
        let wrong: u32 = (0..100)
            .map(|_| {
                let ones = pool(&mut rnd);
                let (_, _, none_apart) = laid(&ones, |_| false);
                wrong_reads(&mut rnd, &ones, &none_apart)
            })
            .sum();
        assert!(wrong > 100, "{wrong}");
    }

    /// A member read before it is written finds the one before it, however it
    /// overlaps it, unless it shares with none.
    #[test]
    fn a_member_read_first_is_right_only_on_its_own() {
        let mut rnd = Rng(0x9e37_79b9_7f4a_7c15);
        let mut wrong = [0; 2];
        for _ in 0..100 {
            let mut ones = pool(&mut rnd);
            ones[0].read_first = true;
            let (mut shares, members, shared) = laid(&ones, |p| p == Some(Pair::Beside));
            wrong[0] += wrong_reads(&mut rnd, &ones, &shared);
            for j in 0..ones.len() {
                (shares[0][j], shares[j][0]) = (false, false);
            }
            let alone = tiles::lay_out(&members, &shares);
            // (Its first read of all finds nothing yet.)
            let seen = wrong_reads(&mut rnd, &ones, &alone);
            assert!(seen <= 1, "{seen}");
            wrong[1] += seen;
        }
        assert!(wrong[0] > 100 && wrong[1] <= 100, "{wrong:?}");
    }

    #[test]
    fn the_level_says_which_pairs_are_apart_and_the_line_counts_them() {
        let pairs = [(0, 1, Pair::Beside), (0, 2, Pair::Textures), (1, 2, Pair::Buffer)];
        let sharing = || (0..3).map(|i| (0..3).map(|j| i != j).collect::<Vec<bool>>()).collect::<Vec<_>>();
        for (level, apart) in [(Level::Off, 3), (Level::Textures, 2), (Level::All, 2), (Level::Buffers, 1)] {
            let mut shares = sharing();
            assert_eq!(keep_apart(&pairs, level, &mut shares), apart);
            let share = (false, level != Level::Off, level == Level::Buffers);
            assert_eq!((shares[0][1], shares[0][2], shares[2][1]), share, "{level:?}");
        }
        let on = spans(0, P);
        let members = [0; 3].map(|_| Formed { desc: texture(), bytes: P as u64, spans: &on });
        let heap = |shares: &[Vec<bool>]| (shares.iter().flatten().filter(|&&s| !s).count() as u64) << 20;
        let said = text(&members, &pairs, &sharing(), heap);
        assert!(said.contains("1 have no byte in common, 1 have a buffer and 1 are textures"), "{said}");
        assert!(said.ends_with("9 MiB not, 7 MiB at 1, 7 MiB at 2, 5 MiB with the buffers at 3"), "{said}");
    }
}
